use laravel::db::{self, Driver};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowRun, MailboxEmail, MailboxRunMessage, MailboxRunWatcher, MailboxWatcher, Workspace};
use crate::services::runs::settings::EffectiveSettings;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_CLAIMED: &str = "claimed";
pub const STATUS_CONSUMED: &str = "consumed";
pub const STATUS_EXPIRED: &str = "expired";

/// A mailbox watcher a run is allowed to receive email for.
pub struct AuthorizedWatcher {
    pub id: String,
    pub mailbox_id: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClaimedMessage {
    pub id: i64,
    pub claim_token: String,
    pub lease_expires_at: String,
    pub email: Value,
}

pub struct PersistedClaim {
    pub message_id: i64,
    pub claim_token: String,
}

/// Replaces the watchers the pending or running run may receive email for.
pub async fn snapshot_authorized_watchers(run: &FlowRun, watchers: &[AuthorizedWatcher]) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let active = FlowRun::query()
            .filter(FlowRun::id.eq(run.id))
            .filter(FlowRun::status.is_in(["pending", "running"]))
            .shared_lock()
            .exists()
            .await?;
        if !active {
            return Ok(());
        }

        MailboxRunWatcher::query()
            .filter(MailboxRunWatcher::flow_run_id.eq(run.id))
            .delete()
            .await?;

        let now = laravel::now().timestamp();
        for watcher in watchers {
            if watcher.id.is_empty() || watcher.mailbox_id.is_empty() {
                continue;
            }

            MailboxRunWatcher::create()
                .flow_run_id(run.id)
                .mailbox_watcher_id(Some(watcher.id.clone()))
                .mailbox_id(Some(watcher.mailbox_id.clone()))
                .watcher_name(&watcher.id)
                .authorized_at(now)
                .await?;
        }

        Ok(())
    })
    .await
}

/// Queues the email for the run when the run is running and was watching the mailbox before the
/// email arrived.
pub async fn publish(
    run: &FlowRun,
    email: &MailboxEmail,
    watcher: &MailboxWatcher,
    payload: &Map<String, Value>,
) -> laravel::Result<bool> {
    db::transaction_with_attempts(3, async |_| {
        let Some(active_run) = FlowRun::query()
            .filter(FlowRun::id.eq(run.id))
            .shared_lock()
            .first()
            .await?
        else {
            return Ok(false);
        };
        if active_run.status != "running"
            || email.mailbox_id != watcher.mailbox_id
            || watcher.flow_id != run.flow_id
            || watcher.id.is_empty()
        {
            return Ok(false);
        }

        let authorized = MailboxRunWatcher::query()
            .filter(MailboxRunWatcher::flow_run_id.eq(run.id))
            .filter(MailboxRunWatcher::mailbox_watcher_id.eq(&watcher.id))
            .filter(MailboxRunWatcher::mailbox_id.eq(&email.mailbox_id))
            .filter(MailboxRunWatcher::watcher_name.eq(&watcher.id))
            .filter(MailboxRunWatcher::authorized_at.le(email.received_at))
            .exists()
            .await?;
        if !authorized {
            return Ok(false);
        }

        let ttl = message_ttl_seconds(&active_run).await?;
        MailboxRunMessage::first_or_create(
            MailboxRunMessage::flow_run_id.eq(run.id)
                & MailboxRunMessage::mailbox_email_id.eq(email.id)
                & MailboxRunMessage::mailbox_watcher_id.eq(&watcher.id),
            MailboxRunMessage::create()
                .flow_run_id(run.id)
                .mailbox_email_id(Some(email.id))
                .mailbox_watcher_id(Some(watcher.id.clone()))
                .watcher_name(&watcher.id)
                .payload(Value::Object(payload.clone()))
                .status(STATUS_PENDING)
                .expires_at(laravel::now().timestamp() + ttl.seconds()),
        )
        .await?;

        Ok(true)
    })
    .await
}

/// Leases the run's oldest available email for the watcher.
pub async fn claim(run: &FlowRun, watcher_name: &str) -> laravel::Result<Option<ClaimedMessage>> {
    let skip_locked = db::default_connection()?.driver() == Driver::Postgres;

    db::transaction_with_attempts(3, async |_| {
        if !run_is_running(run.id).await? {
            return Ok(None);
        }

        let watching = MailboxRunWatcher::query()
            .filter(MailboxRunWatcher::flow_run_id.eq(run.id))
            .filter(MailboxRunWatcher::watcher_name.eq(watcher_name))
            .exists()
            .await?;
        if !watching {
            return Ok(None);
        }

        let now = laravel::now().timestamp();
        let mut query = MailboxRunMessage::query()
            .filter(MailboxRunMessage::flow_run_id.eq(run.id))
            .filter(MailboxRunMessage::watcher_name.eq(watcher_name))
            .filter(MailboxRunMessage::expires_at.gt(now))
            .filter(
                MailboxRunMessage::status.eq(STATUS_PENDING)
                    | (MailboxRunMessage::status.eq(STATUS_CLAIMED) & MailboxRunMessage::lease_expires_at.le(now)),
            )
            .order_by(MailboxRunMessage::created_at.asc())
            .order_by(MailboxRunMessage::id.asc());
        if skip_locked {
            query = query.lock_for_update().skip_locked();
        }
        let Some(message) = query.first().await? else {
            return Ok(None);
        };

        let claim_token = random_token();
        let lease_expires_at = now + lease_seconds().seconds();
        update!(MailboxRunMessage::query().filter(MailboxRunMessage::id.eq(message.id)) {
            status: STATUS_CLAIMED,
            attempts += 1,
            claim_token_hash: Some(sha256(&claim_token)),
            claimed_at: Some(now),
            lease_expires_at: Some(lease_expires_at),
        })
        .await?;

        Ok(Some(ClaimedMessage {
            id: message.id,
            claim_token,
            lease_expires_at: iso8601(&lease_expires_at),
            email: match message.payload.into_inner() {
                payload @ (Value::Object(_) | Value::Array(_)) => payload,
                _ => Value::Array(Vec::new()),
            },
        }))
    })
    .await
}

/// Extends the lease of a claimed email, never past the email's expiry.
pub async fn renew_lease(run: &FlowRun, message_id: i64, claim_token: &str) -> laravel::Result<Option<Timestamp>> {
    db::transaction_with_attempts(3, async |_| {
        if !run_is_running(run.id).await? {
            return Ok(None);
        }

        let Some(mut message) = MailboxRunMessage::query()
            .filter(MailboxRunMessage::id.eq(message_id))
            .filter(MailboxRunMessage::flow_run_id.eq(run.id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(None);
        };
        if message.status != STATUS_CLAIMED {
            return Ok(None);
        }

        let now = laravel::now().timestamp();
        let token_matches = message
            .claim_token_hash
            .as_deref()
            .is_some_and(|stored| constant_time_eq(stored, &sha256(claim_token)));
        let lease_active = message.lease_expires_at.is_some_and(|lease| lease > now);
        if !token_matches || !lease_active || message.expires_at <= now {
            return Ok(None);
        }

        let renewed_until = (now + lease_seconds().seconds()).min(message.expires_at);
        message.update().lease_expires_at(Some(renewed_until)).await?;

        Ok(Some(renewed_until))
    })
    .await
}

/// Marks the emails a finished run received as consumed.
pub async fn acknowledge_persisted_claims(run: &FlowRun, claims: &[PersistedClaim]) -> laravel::Result<()> {
    if claims.is_empty() {
        return Ok(());
    }

    db::transaction_with_attempts(3, async |_| {
        let persisted = FlowRun::query()
            .filter(FlowRun::id.eq(run.id))
            .lock_for_update()
            .first()
            .await?;
        let Some(persisted) = persisted.filter(|persisted| !matches!(persisted.status.as_str(), "pending" | "running"))
        else {
            return Err(laravel::Error::msg(
                "Mailbox claims require a persisted terminal flow run.",
            ));
        };

        for claim in claims {
            if !acknowledge_claim(&persisted, claim.message_id, &claim.claim_token).await? {
                return Err(laravel::Error::msg("Unable to acknowledge a persisted mailbox claim."));
            }
        }

        Ok(())
    })
    .await
}

pub async fn expire_active(run: &FlowRun) -> laravel::Result<()> {
    update!(MailboxRunMessage::query()
        .filter(MailboxRunMessage::flow_run_id.eq(run.id))
        .filter(MailboxRunMessage::status.is_in([STATUS_PENDING, STATUS_CLAIMED])) {
        status: STATUS_EXPIRED,
        expired_at: Some(laravel::now().timestamp()),
        claim_token_hash: None::<String>,
        lease_expires_at: None::<Timestamp>,
    })
    .await?;

    Ok(())
}

/// Expires the queued emails whose time is up, and returns how many.
pub async fn expire_due() -> laravel::Result<u64> {
    let now = laravel::now().timestamp();

    update!(MailboxRunMessage::query()
        .filter(MailboxRunMessage::status.is_in([STATUS_PENDING, STATUS_CLAIMED]))
        .filter(MailboxRunMessage::expires_at.le(now)) {
        status: STATUS_EXPIRED,
        expired_at: Some(now),
        claim_token_hash: None::<String>,
        lease_expires_at: None::<Timestamp>,
    })
    .await
}

async fn acknowledge_claim(run: &FlowRun, message_id: i64, claim_token: &str) -> laravel::Result<bool> {
    let Some(mut message) = MailboxRunMessage::query()
        .filter(MailboxRunMessage::id.eq(message_id))
        .filter(MailboxRunMessage::flow_run_id.eq(run.id))
        .lock_for_update()
        .first()
        .await?
    else {
        return Ok(false);
    };

    let token_matches = message
        .claim_token_hash
        .as_deref()
        .is_some_and(|stored| constant_time_eq(stored, &sha256(claim_token)));
    if !token_matches {
        return Ok(false);
    }
    if message.status == STATUS_CONSUMED {
        return Ok(true);
    }
    if message.status != STATUS_CLAIMED {
        return Ok(false);
    }

    message
        .update()
        .status(STATUS_CONSUMED)
        .consumed_at(Some(laravel::now().timestamp()))
        .lease_expires_at(None::<Timestamp>)
        .await?;

    Ok(true)
}

async fn run_is_running(run_id: i64) -> laravel::Result<bool> {
    FlowRun::query()
        .filter(FlowRun::id.eq(run_id))
        .filter(FlowRun::status.eq("running"))
        .shared_lock()
        .exists()
        .await
}

async fn message_ttl_seconds(run: &FlowRun) -> laravel::Result<i64> {
    let ttl = laravel::config()
        .section::<Puppetflow>()
        .runner_api
        .mailbox_message_ttl_seconds
        .max(60);
    let Some(flow) = Flow::find(&run.flow_id).await? else {
        return Ok(ttl);
    };
    let workspace = Workspace::find(&flow.workspace_id).await?;
    let timeout = EffectiveSettings::new(&flow, workspace.as_ref())
        .timeout_seconds()
        .await?;

    Ok(ttl.max(timeout + 60))
}

fn lease_seconds() -> i64 {
    laravel::config()
        .section::<Puppetflow>()
        .runner_api
        .mailbox_lease_seconds
        .max(5)
}

fn random_token() -> String {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).expect("the operating system's random source is available");

    hex::encode(bytes)
}

fn sha256(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

fn iso8601(value: &Timestamp) -> String {
    value.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}
