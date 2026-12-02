use laravel::db;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use super::{
    DELIVERY_AWAITING_RUN, DELIVERY_DELIVERED, DELIVERY_FAILED, DELIVERY_PENDING, DELIVERY_UNMATCHED,
    RETRYABLE_STATUSES, SENDER_AUTHENTICATION_UNVERIFIED, delivery_settings, run_queue,
};
use crate::models::{
    FlowRun, Mailbox, MailboxDomain, MailboxEmail, MailboxRunWatcher, MailboxWatcher, MailboxWatcherRule,
};
use crate::services::integration::mailbox::rules;

enum Claim {
    Done(bool),
    Attempt {
        email: MailboxEmail,
        attempt: i32,
        max_attempts: i64,
    },
}

struct Published {
    delivered: bool,
    matched: bool,
    matched_without_delivery: bool,
}

/// Hands the email to the running runs whose mailbox watchers match it, and records the attempt.
pub async fn deliver(email: &MailboxEmail) -> laravel::Result<bool> {
    let (claimed, attempt, max_attempts) = match claim_attempt(email.id).await? {
        Claim::Done(delivered) => return Ok(delivered),
        Claim::Attempt {
            email,
            attempt,
            max_attempts,
        } => (email, attempt, max_attempts),
    };

    match publish_to_watchers(&claimed).await {
        Ok(published) => {
            finalize_attempt(claimed.id, attempt, max_attempts, &published).await?;

            Ok(published.delivered)
        }
        Err(error) => {
            fail_attempt(claimed.id, attempt, &error).await?;

            Err(error)
        }
    }
}

/// Retries the deliveries that are due, and returns how many were delivered.
pub async fn retry_pending(limit: u64) -> laravel::Result<u64> {
    let settings = delivery_settings();
    let retry_before = laravel::now().timestamp() - settings.retry_after_seconds.seconds();
    let emails = MailboxEmail::query()
        .filter(MailboxEmail::delivery_status.is_in(RETRYABLE_STATUSES))
        .filter(MailboxEmail::delivery_attempts.lt(i32::try_from(settings.max_attempts).unwrap_or(i32::MAX)))
        .filter(MailboxEmail::delivery_attempted_at.is_null() | MailboxEmail::delivery_attempted_at.le(retry_before))
        .order_by(MailboxEmail::id.asc())
        .limit(limit.max(1))
        .get()
        .await?;

    let mut delivered = 0;
    for email in &emails {
        if let Ok(true) = deliver(email).await {
            delivered += 1;
        }
    }

    Ok(delivered)
}

async fn claim_attempt(email_id: i64) -> laravel::Result<Claim> {
    db::transaction_with_attempts(3, async |_| {
        let Some(mut locked) = MailboxEmail::query()
            .filter(MailboxEmail::id.eq(email_id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(Claim::Done(false));
        };
        if locked.delivery_status == DELIVERY_DELIVERED {
            return Ok(Claim::Done(true));
        }

        let attempted_at = laravel::now().timestamp();
        let settings = delivery_settings();
        let recently_attempted = locked
            .delivery_attempted_at
            .is_some_and(|previous| previous > attempted_at - settings.retry_after_seconds.seconds());
        if !RETRYABLE_STATUSES.contains(&locked.delivery_status.as_str()) || recently_attempted {
            return Ok(Claim::Done(false));
        }

        let max_attempts = i32::try_from(settings.max_attempts).unwrap_or(i32::MAX);
        let expired = locked
            .delivery_deadline_at
            .is_some_and(|deadline| deadline <= attempted_at);
        if locked.delivery_attempts >= max_attempts || expired {
            locked
                .update()
                .delivery_status(DELIVERY_FAILED)
                .delivery_attempts(max_attempts)
                .delivery_last_error(Some("Delivery window or attempt limit exhausted.".to_owned()))
                .delivery_attempted_at(Some(attempted_at))
                .await?;

            return Ok(Claim::Done(false));
        }

        let attempt = locked.delivery_attempts + 1;
        locked
            .update()
            .delivery_status(DELIVERY_PENDING)
            .delivery_attempts(attempt)
            .delivery_last_error(None::<String>)
            .delivery_attempted_at(Some(attempted_at))
            .await?;

        Ok(Claim::Attempt {
            email: locked,
            attempt,
            max_attempts: settings.max_attempts,
        })
    })
    .await
}

async fn publish_to_watchers(email: &MailboxEmail) -> laravel::Result<Published> {
    let mut published = Published {
        delivered: false,
        matched: false,
        matched_without_delivery: false,
    };

    for watcher in deliverable_watchers(&email.mailbox_id).await? {
        let watcher_rules = MailboxWatcherRule::query()
            .filter(MailboxWatcherRule::mailbox_watcher_id.eq(&watcher.id))
            .get()
            .await?;
        if !rules::evaluate(&watcher_rules, email) {
            continue;
        }
        published.matched = true;

        let parsed_value = match watcher.extract_expression.as_deref() {
            Some(expression) if watcher.extract_enabled && !expression.is_empty() && expression != "0" => {
                rules::extract_parsed_value(expression, email, &watcher.extract_mode)
            }
            _ => None,
        };
        let payload = payload(email, parsed_value.as_deref());

        let authorized_run_ids: Vec<i64> = MailboxRunWatcher::query()
            .filter(MailboxRunWatcher::mailbox_watcher_id.eq(&watcher.id))
            .filter(MailboxRunWatcher::mailbox_id.eq(&email.mailbox_id))
            .filter(MailboxRunWatcher::watcher_name.eq(&watcher.id))
            .pluck(MailboxRunWatcher::flow_run_id)
            .await?;
        let runs = if authorized_run_ids.is_empty() {
            Vec::new()
        } else {
            FlowRun::query()
                .filter(FlowRun::flow_id.eq(&watcher.flow_id))
                .filter(FlowRun::status.eq("running"))
                .filter(FlowRun::id.is_in(authorized_run_ids))
                .get()
                .await?
        };

        let mut watcher_delivered = false;
        for run in &runs {
            let sent = run_queue::publish(run, email, &watcher, &payload).await?;
            watcher_delivered = sent || watcher_delivered;
            published.delivered = sent || published.delivered;
        }
        published.matched_without_delivery = !watcher_delivered || published.matched_without_delivery;
    }

    Ok(published)
}

/// The active watchers of an active mailbox on an active domain.
async fn deliverable_watchers(mailbox_id: &str) -> laravel::Result<Vec<MailboxWatcher>> {
    let Some(mailbox) = Mailbox::query()
        .filter(Mailbox::id.eq(mailbox_id))
        .filter(Mailbox::is_active.eq(true))
        .filter(Mailbox::stale.eq(false))
        .first()
        .await?
    else {
        return Ok(Vec::new());
    };
    let domain_active = MailboxDomain::query()
        .filter(MailboxDomain::id.eq(mailbox.domain_id))
        .filter(MailboxDomain::is_active.eq(true))
        .filter(MailboxDomain::stale.eq(false))
        .exists()
        .await?;
    if !domain_active {
        return Ok(Vec::new());
    }

    MailboxWatcher::query()
        .filter(MailboxWatcher::mailbox_id.eq(mailbox_id))
        .filter(MailboxWatcher::is_active.eq(true))
        .filter(MailboxWatcher::stale.eq(false))
        .get()
        .await
}

async fn finalize_attempt(
    email_id: i64,
    attempt: i32,
    max_attempts: i64,
    published: &Published,
) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let Some(mut locked) = MailboxEmail::query()
            .filter(MailboxEmail::id.eq(email_id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(());
        };
        if !is_current_attempt(&locked, attempt) {
            return Ok(());
        }

        let now = laravel::now().timestamp();
        let retryable = published.matched
            && published.matched_without_delivery
            && i64::from(attempt) < max_attempts
            && locked.delivery_deadline_at.is_none_or(|deadline| deadline > now);
        let status = if retryable {
            DELIVERY_AWAITING_RUN
        } else if published.matched_without_delivery {
            DELIVERY_FAILED
        } else if published.delivered {
            DELIVERY_DELIVERED
        } else {
            DELIVERY_UNMATCHED
        };
        let last_error = if retryable {
            Some("Matching watcher found, but no authorized running run accepted delivery.".to_owned())
        } else if published.matched_without_delivery {
            Some("No authorized running run accepted delivery before the retry limit.".to_owned())
        } else {
            None
        };
        let delivered_at = published.delivered.then(|| locked.delivered_at.unwrap_or(now));

        locked
            .update()
            .delivery_status(status)
            .delivery_last_error(last_error)
            .delivered_at(delivered_at)
            .await?;

        Ok(())
    })
    .await
}

async fn fail_attempt(email_id: i64, attempt: i32, error: &laravel::Error) -> laravel::Result<()> {
    let error_kind = error_kind(error);

    db::transaction_with_attempts(3, async |_| {
        let Some(mut locked) = MailboxEmail::query()
            .filter(MailboxEmail::id.eq(email_id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(());
        };
        if !is_current_attempt(&locked, attempt) {
            return Ok(());
        }

        locked
            .update()
            .delivery_status(DELIVERY_FAILED)
            .delivery_last_error(Some(error_kind.clone()))
            .delivery_attempted_at(Some(laravel::now().timestamp()))
            .await?;

        Ok(())
    })
    .await
}

fn is_current_attempt(email: &MailboxEmail, attempt: i32) -> bool {
    email.delivery_status != DELIVERY_DELIVERED && email.delivery_attempts == attempt
}

/// The error's type rather than its message, which may carry email content.
fn error_kind(error: &laravel::Error) -> String {
    let debug = format!("{error:?}");
    let kind = debug
        .split(|character: char| !(character.is_alphanumeric() || character == '_' || character == ':'))
        .find(|part| !part.is_empty())
        .unwrap_or("Error");

    kind.to_owned()
}

fn payload(email: &MailboxEmail, parsed_value: Option<&str>) -> Map<String, Value> {
    let body = match email.text_body.as_deref() {
        Some(text) if !text.is_empty() && text != "0" => Some(text.to_owned()),
        _ => email.html_body.clone(),
    };

    let Value::Object(payload) = json!({
        "from": email.from_address,
        "sender_authentication": SENDER_AUTHENTICATION_UNVERIFIED,
        "to": email.to_address,
        "subject": email.subject,
        "text": email.text_body,
        "html": email.html_body,
        "parsed": parsed_value,
        "body": body,
        "date": email.date.as_ref().map(iso8601),
        "parsed_value": parsed_value,
        "received_at": iso8601(&email.received_at),
    }) else {
        unreachable!("a JSON object literal is an object");
    };

    payload
}

fn iso8601(value: &Timestamp) -> String {
    value.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}
