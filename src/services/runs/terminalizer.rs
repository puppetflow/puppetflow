use laravel::cache;
use laravel::db::{self, col};
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::models::{Flow, FlowRun};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::runs::production;
use crate::services::flow::action_dispatcher;
use crate::services::mailbox::run_queue::{self, PersistedClaim};
use crate::services::runs::{retention, sanitizer, serialization, settings};
use crate::services::runtime::output::MailboxClaim;
use crate::services::runtime::signals;
use crate::services::storage::accounting;
use crate::services::storage::finalizer::{self, RunArtifactSummary};
use crate::services::storage::paths::RunPaths;
use crate::services::storage::quota::InstanceStorageQuotaExceeded;
use crate::support::coerce;
use crate::support::json_column::JsonText;

/// The columns a terminal update writes; `None` leaves a column untouched.
#[derive(Clone, Debug, Default)]
pub struct TerminalAttributes {
    pub status: String,
    pub error_message: Option<Option<String>>,
    pub output: Option<Option<Value>>,
    pub console_logs: Option<Value>,
    pub action_logs: Option<Option<Value>>,
    pub duration_ms: Option<Option<i32>>,
    pub legend: Option<Option<String>>,
    pub meta: Option<Option<Value>>,
    pub internal_meta: Option<Option<Value>>,
    pub cancellation_requested_at: Option<Timestamp>,
    pub artifacts: Option<RunArtifactSummary>,
}

impl TerminalAttributes {
    pub fn status(status: &str) -> Self {
        Self {
            status: status.to_owned(),
            ..Self::default()
        }
    }

    fn apply(&self, run: &mut FlowRun) {
        run.status = self.status.clone();
        if let Some(error_message) = &self.error_message {
            run.error_message = error_message.clone();
        }
        if let Some(output) = &self.output {
            run.output = output.clone().into();
        }
        if let Some(console_logs) = &self.console_logs {
            run.console_logs = Some(console_logs.clone()).into();
        }
        if let Some(action_logs) = &self.action_logs {
            run.action_logs = action_logs.clone().into();
        }
        if let Some(duration_ms) = self.duration_ms {
            run.duration_ms = duration_ms;
        }
        if let Some(legend) = &self.legend {
            run.legend = legend.clone();
        }
        if let Some(meta) = &self.meta {
            run.meta = meta.clone().into();
        }
        if let Some(internal_meta) = &self.internal_meta {
            run.internal_meta = internal_meta.clone().into();
        }
        if let Some(requested_at) = self.cancellation_requested_at {
            run.cancellation_requested_at = Some(requested_at);
        }
        if let Some(artifacts) = self.artifacts {
            run.screenshots_count = artifacts.screenshots_count;
            run.downloads_count = artifacts.downloads_count;
            run.has_recording = artifacts.has_recording;
        }
    }

    async fn write(&self, run_id: i64) -> laravel::Result<()> {
        let mut update = FlowRun::query()
            .filter(FlowRun::id.eq(run_id))
            .update()
            .status(self.status.clone());
        if let Some(error_message) = &self.error_message {
            update = update.error_message(error_message.clone());
        }
        if let Some(output) = &self.output {
            update = update.output(output.clone());
        }
        if let Some(console_logs) = &self.console_logs {
            update = update.console_logs(Some(console_logs.clone()));
        }
        if let Some(action_logs) = &self.action_logs {
            update = update.action_logs(action_logs.clone());
        }
        if let Some(duration_ms) = self.duration_ms {
            update = update.duration_ms(duration_ms);
        }
        if let Some(legend) = &self.legend {
            update = update.legend(legend.clone());
        }
        if let Some(meta) = &self.meta {
            update = update.meta(meta.clone());
        }
        if let Some(internal_meta) = &self.internal_meta {
            update = update.internal_meta(internal_meta.clone());
        }
        if let Some(requested_at) = self.cancellation_requested_at {
            update = update.cancellation_requested_at(Some(requested_at));
        }
        if let Some(artifacts) = self.artifacts {
            update = update
                .screenshots_count(artifacts.screenshots_count)
                .downloads_count(artifacts.downloads_count)
                .has_recording(artifacts.has_recording);
        }
        update.await?;

        Ok(())
    }
}

/// Persists the terminal state of a running run, then updates the flow summary, dispatches the
/// flow actions and enforces run retention, unless the run was cancelled meanwhile.
pub async fn finish_execution(
    flow: &Flow,
    run: &mut FlowRun,
    attributes: TerminalAttributes,
    mailbox_claims: &[MailboxClaim],
    summary_result: Value,
) -> laravel::Result<String> {
    let status = persist_running(run, attributes, mailbox_claims).await?;
    if status == "cancelled" {
        return Ok(status);
    }

    update_flow_summary(
        flow,
        run,
        Some(serialization::redact_resolved_secrets(run, summary_result)),
    )
    .await?;
    action_dispatcher::dispatch_actions(flow, run).await?;
    retention::enforce(flow).await;

    Ok(status)
}

/// Persists the terminal state of a run that must still be running.
pub async fn persist_running(
    run: &mut FlowRun,
    attributes: TerminalAttributes,
    mailbox_claims: &[MailboxClaim],
) -> laravel::Result<String> {
    let run_id = run.id;
    let mirror = run.clone();
    let (status, mirror) = db::transaction_with_attempts(3, async |_| {
        let Some(mut persisted) = lock(run_id).await? else {
            return Err(laravel::Error::msg("Run is no longer active."));
        };
        if persisted.status != "running" {
            return Err(laravel::Error::msg("Run is no longer active."));
        }

        let attributes = apply_cancellation(&persisted, run_id, attributes.clone()).await;
        let mut mirror = mirror.clone();
        persist_locked(&mut persisted, &mut mirror, &attributes, mailbox_claims).await?;

        Ok((attributes.status, mirror))
    })
    .await?;
    *run = mirror;

    Ok(status)
}

/// Cancels a pending or running run, returning whether it was still active.
pub async fn cancel_active_run(run: &mut FlowRun, message: &str) -> laravel::Result<bool> {
    let run_id = run.id;
    let mirror = run.clone();
    let cancelled = db::transaction_with_attempts(3, async |_| {
        let Some(mut persisted) = lock(run_id).await? else {
            return Ok(None);
        };
        if !["pending", "running"].contains(&persisted.status.as_str()) {
            return Ok(None);
        }

        let mut attributes = TerminalAttributes::status("cancelled");
        attributes.cancellation_requested_at = Some(
            persisted
                .cancellation_requested_at
                .unwrap_or_else(|| laravel::now().timestamp()),
        );
        attributes.error_message = Some(Some(message.to_owned()));
        if persisted.status == "running" {
            attributes.duration_ms = Some(duration_ms(&persisted));
        }
        let mut mirror = mirror.clone();
        persist_locked(&mut persisted, &mut mirror, &attributes, &[]).await?;

        Ok(Some(mirror))
    })
    .await?;

    match cancelled {
        Some(mirror) => {
            *run = mirror;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Terminates a run whose worker stopped reporting: cancelled when cancellation was requested,
/// failed once its timeout and `grace_seconds` have passed. Returns the terminal status.
pub async fn recover_stale_run(
    run: &mut FlowRun,
    now: Timestamp,
    grace_seconds: i64,
) -> laravel::Result<Option<String>> {
    let run_id = run.id;
    let mirror = run.clone();
    let recovered = db::transaction_with_attempts(3, async |_| {
        let Some(mut persisted) = lock(run_id).await? else {
            return Ok(None);
        };
        if persisted.status != "running" {
            return Ok(None);
        }

        let attributes = if persisted.cancellation_requested_at.is_some() {
            let mut attributes = TerminalAttributes::status("cancelled");
            attributes.error_message = Some(Some(
                persisted
                    .error_message
                    .clone()
                    .filter(|message| !message.is_empty() && message != "0")
                    .unwrap_or_else(|| "Cancelled by user.".to_owned()),
            ));
            attributes.duration_ms = Some(duration_ms(&persisted));
            attributes
        } else {
            let timeout = match Flow::find(&persisted.flow_id).await? {
                Some(flow) => settings::timeout_seconds(&flow).await?,
                None => 300,
            };
            let Some(running_at) = persisted.running_at else {
                return Ok(None);
            };
            let expires_at = running_at.as_second() + timeout + grace_seconds.max(0);
            if expires_at > now.as_second()
                || (expires_at == now.as_second() && running_at.subsec_nanosecond() > now.subsec_nanosecond())
            {
                return Ok(None);
            }

            let mut attributes = TerminalAttributes::status("error");
            attributes.error_message = Some(Some(
                "Run worker stopped before reporting a terminal status.".to_owned(),
            ));
            attributes.duration_ms = Some(duration_ms(&persisted));
            attributes
        };
        let mut mirror = mirror.clone();
        persist_locked(&mut persisted, &mut mirror, &attributes, &[]).await?;

        Ok(Some((attributes.status, mirror)))
    })
    .await?;

    Ok(recovered.map(|(status, mirror)| {
        *run = mirror;
        status
    }))
}

/// Fails a run whose job failed before or while running, returning whether it was failed.
pub async fn fail_queued_run(run: &mut FlowRun, error: Option<&laravel::Error>) -> laravel::Result<bool> {
    let message = safe_error_message(run, error.map(ToString::to_string));
    let artifacts = match finalize_artifacts(run).await {
        Ok(summary) => summary,
        Err(error) if error.is::<InstanceStorageQuotaExceeded>() => stored_artifact_summary(run).await?,
        Err(error) => return Err(error),
    };
    let mut console_logs = match run.console_logs.as_ref() {
        Some(Value::Array(logs)) => logs.clone(),
        Some(logs @ Value::Object(_)) => coerce::array_values(logs)
            .unwrap_or_default()
            .into_iter()
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    console_logs.push(console_entry("error", &message));
    let action_logs = match sanitizer::extract_action_logs(run, false).await? {
        Some(logs) => Some(logs),
        None => run.action_logs.as_ref().cloned(),
    };

    let mut attributes = TerminalAttributes::status("error");
    attributes.error_message = Some(Some(message.clone()));
    attributes.console_logs = Some(Value::Array(console_logs));
    attributes.action_logs = Some(action_logs.map(|logs| serialization::redact_resolved_secrets(run, logs)));
    attributes.duration_ms = Some(duration_ms(run).or(run.duration_ms));
    attributes.artifacts = Some(artifacts);

    let run_id = run.id;
    let mirror = run.clone();
    let failed = db::transaction_with_attempts(3, async |_| {
        let Some(mut persisted) = lock(run_id).await? else {
            return Ok(None);
        };
        if !["pending", "running"].contains(&persisted.status.as_str()) {
            return Ok(None);
        }

        let attributes = apply_cancellation(&persisted, run_id, attributes.clone()).await;
        let mut mirror = mirror.clone();
        persist_locked(&mut persisted, &mut mirror, &attributes, &[]).await?;

        Ok(Some((attributes.status, mirror)))
    })
    .await?;

    let Some((status, mirror)) = failed else {
        return Ok(false);
    };
    *run = mirror;
    if status == "error" {
        update_failure_summary(run, Value::String(message)).await?;
    }

    Ok(status == "error")
}

/// Fails a run left running by its worker, returning whether it was failed.
pub async fn fail_interrupted_run(run: &mut FlowRun, message: &str) -> laravel::Result<bool> {
    let Some(fresh) = FlowRun::find(run.id).await? else {
        return Err(laravel::abort(404));
    };
    *run = fresh;
    if run.status != "running" {
        return Ok(false);
    }

    let mut attributes = TerminalAttributes::status("error");
    attributes.error_message = Some(Some(safe_error_message(run, Some(message.to_owned()))));
    attributes.duration_ms = Some(duration_ms(run));
    let status = persist_running(run, attributes, &[]).await?;
    if status == "error" {
        update_failure_summary(run, Value::String(message.to_owned())).await?;
    }

    Ok(status == "error")
}

pub async fn record_terminal_failure(run: &mut FlowRun, error: Value) -> laravel::Result<()> {
    production::handle_terminal_run(run).await;
    update_failure_summary(run, error).await
}

/// Moves the run's workspace artifacts to durable storage and summarizes them. When the instance
/// storage quota is exceeded the workspace is discarded and the error is returned.
pub async fn finalize_artifacts(run: &mut FlowRun) -> laravel::Result<RunArtifactSummary> {
    let paths = RunPaths::of(run).await?;
    let mut summary = match finalizer::finalize_run(run, &paths, None).await {
        Ok(summary) => summary,
        Err(error) if error.is::<InstanceStorageQuotaExceeded>() => {
            finalizer::discard_workspace(&paths).await?;
            return Err(error);
        }
        Err(error) => {
            laravel::report(error);
            finalizer::workspace_summary(&paths).await?
        }
    };
    summary.has_recording = feature_flags::enabled("recording_enabled").await? && summary.has_recording;

    Ok(summary)
}

pub async fn stored_artifact_summary(run: &FlowRun) -> laravel::Result<RunArtifactSummary> {
    let mut summary = finalizer::stored_summary(run.id).await?;
    summary.has_recording = feature_flags::enabled("recording_enabled").await? && summary.has_recording;

    Ok(summary)
}

/// Records the run as the flow's latest result, unless a newer run of the flow exists. `result`
/// `None` only touches `last_run_at`.
pub async fn update_flow_summary(flow: &Flow, run: &FlowRun, result: Option<Value>) -> laravel::Result<()> {
    let mut query = db::table("flows").filter(col("id").eq(flow.id.as_str()));
    if let Some(created_at) = run.created_at {
        let newer = db::table("flow_runs")
            .filter(col("flow_runs.flow_id").eq(col("flows.id")))
            .filter(
                col("flow_runs.created_at").gt(created_at)
                    | (col("flow_runs.created_at").eq(created_at) & col("flow_runs.id").gt(run.id)),
            );
        query = query.filter(!db::exists(newer));
    }
    let now = laravel::now().timestamp();
    match result {
        Some(result) => {
            query
                .update(db::values! { last_run_result: JsonText(result), last_run_at: now })
                .await?
        }
        None => query.update(db::values! { last_run_at: now }).await?,
    };

    Ok(())
}

/// Whether the run was cancelled, in the database or through the kill switch in the cache.
pub async fn is_cancelled(run_id: i64) -> bool {
    let persisted = FlowRun::query()
        .filter(FlowRun::id.eq(run_id))
        .filter(FlowRun::status.eq("cancelled") | !FlowRun::cancellation_requested_at.is_null())
        .exists()
        .await
        .unwrap_or(false);
    if persisted {
        return true;
    }

    kill_requested(run_id).await
}

pub async fn cancelled_message(run_id: i64) -> String {
    let persisted: Option<Option<String>> = FlowRun::query()
        .filter(FlowRun::id.eq(run_id))
        .value(FlowRun::error_message)
        .await
        .ok()
        .flatten();
    if let Some(message) = persisted.flatten().filter(|message| !message.is_empty()) {
        return message;
    }

    let by = cache::get::<Value>(&format!("flow_run_killed_by:{run_id}"))
        .await
        .ok()
        .flatten()
        .filter(coerce::truthy)
        .as_ref()
        .and_then(coerce::scalar_string);

    match by {
        Some(by) => format!("Cancelled by user {by}."),
        None => "Cancelled by user.".to_owned(),
    }
}

pub fn console_entry(level: &str, message: &str) -> Value {
    json!({
        "level": level,
        "message": message,
        "ts": crate::support::json::format(&laravel::now().timestamp()),
    })
}

/// Milliseconds since the run started running, or `None` before it ran.
pub fn duration_ms(run: &FlowRun) -> Option<i32> {
    let running_at = run.running_at?;
    let elapsed = laravel::now().timestamp().as_millisecond() - running_at.as_millisecond();

    Some(i32::try_from(elapsed.max(0)).unwrap_or(i32::MAX))
}

/// The run's resolved secrets redacted from a text value.
pub fn redact_text(run: &FlowRun, value: Option<String>) -> Option<String> {
    let value = value?;
    match serialization::redact_resolved_secrets(run, Value::String(value.clone())) {
        Value::String(redacted) => Some(redacted),
        _ => Some(value),
    }
}

async fn kill_requested(run_id: i64) -> bool {
    cache::get::<Value>(&format!("flow_run_kill:{run_id}"))
        .await
        .ok()
        .flatten()
        .is_some_and(|value| coerce::to_bool(&value))
}

async fn lock(run_id: i64) -> laravel::Result<Option<FlowRun>> {
    FlowRun::query()
        .filter(FlowRun::id.eq(run_id))
        .lock_for_update()
        .first()
        .await
}

async fn persist_locked(
    persisted: &mut FlowRun,
    run: &mut FlowRun,
    attributes: &TerminalAttributes,
    mailbox_claims: &[MailboxClaim],
) -> laravel::Result<()> {
    attributes.write(persisted.id).await?;
    attributes.apply(persisted);
    attributes.apply(run);
    accounting::refresh(persisted).await?;
    run.recording_size_bytes = persisted.recording_size_bytes;
    run.screenshots_size_bytes = persisted.screenshots_size_bytes;
    run.downloads_size_bytes = persisted.downloads_size_bytes;
    run.sniff_bodies_size_bytes = persisted.sniff_bodies_size_bytes;
    run.flow_data_size_bytes = persisted.flow_data_size_bytes;
    run.console_logs_size_bytes = persisted.console_logs_size_bytes;
    run.storage_size_bytes = persisted.storage_size_bytes;

    production::handle_locked_terminal_run(persisted, Some(run)).await?;
    let claims: Vec<PersistedClaim> = mailbox_claims
        .iter()
        .map(|claim| PersistedClaim {
            message_id: claim.message_id,
            claim_token: claim.claim_token.clone(),
        })
        .collect();
    run_queue::acknowledge_persisted_claims(run, &claims).await?;
    run_queue::expire_active(run).await?;
    signals::expire_waiting(run.id).await
}

async fn apply_cancellation(
    persisted: &FlowRun,
    run_id: i64,
    mut attributes: TerminalAttributes,
) -> TerminalAttributes {
    let cancelled = persisted.cancellation_requested_at.is_some() || kill_requested(run_id).await;
    if cancelled {
        attributes.status = "cancelled".to_owned();
        attributes.error_message = Some(Some(cancelled_message(run_id).await));
    }

    attributes
}

async fn update_failure_summary(run: &FlowRun, error: Value) -> laravel::Result<()> {
    let Some(flow) = Flow::find(&run.flow_id).await? else {
        return Ok(());
    };
    let safe_error = serialization::redact_resolved_secrets(run, error);
    let result = if coerce::is_array(&safe_error) {
        safe_error
    } else {
        json!({ "error": safe_error })
    };

    update_flow_summary(&flow, run, Some(result)).await
}

fn safe_error_message(run: &FlowRun, error: Option<String>) -> String {
    redact_text(
        run,
        Some(error.unwrap_or_else(|| "Job failed unexpectedly.".to_owned())),
    )
    .unwrap_or_else(|| "Job failed unexpectedly.".to_owned())
}
