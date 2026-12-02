use std::time::Instant;

use indexmap::IndexMap;
use laravel::cache;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{Flow, FlowRun};
use crate::proprietary::services::licensing::guard;
use crate::services::runs::terminalizer::{self, TerminalAttributes};
use crate::services::runs::{bootstrapper, sanitizer, serialization, settings};
use crate::services::runtime::engine::{self, ExecutionResult};
use crate::services::storage::finalizer::RunArtifactSummary;
use crate::services::storage::paths;
use crate::services::storage::quota::InstanceStorageQuotaExceeded;
use crate::services::variable::resolver::VarsEnvEntry;
use crate::support::coerce;

/// Executes a pending run while holding its artifact writer lock.
pub async fn process(run: &mut FlowRun) -> laravel::Result<()> {
    let timeout = match Flow::find(&run.flow_id).await? {
        Some(flow) => settings::timeout_seconds(&flow).await?,
        None => 300,
    };

    cache::lock(&paths::writer_lock_name(run.id), (300.max(timeout + 180)).seconds())?
        .block(30.seconds())
        .get(move || async move {
            let Some(fresh) = FlowRun::find(run.id).await? else {
                return Ok(());
            };
            *run = fresh;

            process_with_writer_lock(run).await
        })
        .await
}

/// Marks a pending run as running; fails when another worker already took it.
pub async fn mark_running(run: &mut FlowRun) -> laravel::Result<()> {
    let running_at = laravel::now().timestamp();
    let updated = FlowRun::query()
        .filter(FlowRun::id.eq(run.id))
        .filter(FlowRun::status.eq("pending"))
        .update()
        .status("running".to_owned())
        .running_at(Some(running_at))
        .console_logs(Some(json!([])))
        .updated_at(Some(running_at))
        .await?;
    if updated != 1 {
        return Err(laravel::Error::msg("Run is no longer pending."));
    }

    run.status = "running".to_owned();
    run.running_at = Some(running_at);
    run.console_logs = Some(json!([])).into();

    Ok(())
}

async fn process_with_writer_lock(run: &mut FlowRun) -> laravel::Result<()> {
    guard::ensure("flow worker").await?;
    if terminalizer::is_cancelled(run.id).await {
        if let Some(fresh) = FlowRun::find(run.id).await? {
            *run = fresh;
        }
        if run.status == "running" {
            let mut attributes = TerminalAttributes::status("cancelled");
            attributes.error_message = Some(Some(terminalizer::cancelled_message(run.id).await));
            terminalizer::persist_running(run, attributes, &[]).await?;
        }

        return Ok(());
    }

    let (flow, resolved_input, vars_env) = bootstrapper::bootstrap(run).await?;

    execute(run, &flow, &resolved_input, &vars_env).await
}

#[derive(Default)]
struct ExecutionState {
    console_logs: Vec<Value>,
    result: Option<ExecutionResult>,
    artifacts: Option<RunArtifactSummary>,
    action_logs: Option<Value>,
}

async fn execute(
    run: &mut FlowRun,
    flow: &Flow,
    resolved_input: &Value,
    vars_env: &IndexMap<String, VarsEnvEntry>,
) -> laravel::Result<()> {
    let started = Instant::now();
    let mut state = ExecutionState::default();

    let outcome = run_and_finish(run, flow, resolved_input, vars_env, started, &mut state).await;
    match outcome {
        Ok(()) => Ok(()),
        Err(error) => handle_execution_failure(error, run, flow, state, started).await,
    }
}

async fn run_and_finish(
    run: &mut FlowRun,
    flow: &Flow,
    resolved_input: &Value,
    vars_env: &IndexMap<String, VarsEnvEntry>,
    started: Instant,
    state: &mut ExecutionState,
) -> laravel::Result<()> {
    let result = match engine::execute(flow, run, &mut state.console_logs, vars_env, resolved_input).await {
        Ok(result) => result,
        Err(failure) => {
            state.result = Some(failure.result);
            return Err(failure.error);
        }
    };
    state.result = Some(result.clone());

    state.action_logs = match sanitizer::extract_action_logs(run, true).await? {
        Some(action_logs) => Some(action_logs),
        None => result.action_logs.clone(),
    };
    let artifacts = terminalizer::finalize_artifacts(run).await?;
    state.artifacts = Some(artifacts);

    let mut attributes = result_attributes(
        run,
        flow,
        &result,
        &state.console_logs,
        elapsed_ms(started),
        artifacts,
        state.action_logs.clone(),
    );

    if terminalizer::is_cancelled(run.id).await {
        attributes.status = "cancelled".to_owned();
        attributes.error_message = Some(Some(terminalizer::cancelled_message(run.id).await));
        terminalizer::persist_running(run, attributes, &result.mailbox_claims).await?;

        return Ok(());
    }

    attributes.status = "success".to_owned();
    attributes.error_message = Some(None);
    if !flow.always_success_response && coerce::get_str(&result.output, "status") == Some("error") {
        attributes.status = "error".to_owned();
        let message = coerce::array_get(&result.output, "message")
            .filter(|message| !message.is_null())
            .and_then(coerce::scalar_string);
        attributes.error_message = Some(terminalizer::redact_text(run, message));
    }
    let summary = attributes.output.clone().flatten().unwrap_or(Value::Null);
    terminalizer::finish_execution(flow, run, attributes, &result.mailbox_claims, summary).await?;

    Ok(())
}

fn result_attributes(
    run: &FlowRun,
    flow: &Flow,
    result: &ExecutionResult,
    console_logs: &[Value],
    duration_ms: i32,
    artifacts: RunArtifactSummary,
    action_logs: Option<Value>,
) -> TerminalAttributes {
    let output = &result.output;

    TerminalAttributes {
        output: Some(Some(redact(run, sanitizer::clean_output(output.clone(), flow)))),
        console_logs: Some(Value::Array(console_logs.to_vec())),
        action_logs: Some(action_logs.map(|logs| redact(run, logs))),
        duration_ms: Some(Some(duration_ms)),
        legend: Some(terminalizer::redact_text(run, sanitizer::extract_legend(output))),
        meta: Some(sanitizer::extract_meta(output).map(|meta| redact(run, meta))),
        internal_meta: Some(
            sanitizer::extract_internal_meta(result.internal_output.clone()).map(|meta| redact(run, meta)),
        ),
        artifacts: Some(artifacts),
        ..TerminalAttributes::status("running")
    }
}

async fn handle_execution_failure(
    error: laravel::Error,
    run: &mut FlowRun,
    flow: &Flow,
    state: ExecutionState,
    started: Instant,
) -> laravel::Result<()> {
    let ExecutionState {
        mut console_logs,
        result,
        artifacts,
        action_logs,
    } = state;
    let artifacts = match artifacts {
        Some(artifacts) => artifacts,
        None if error.is::<InstanceStorageQuotaExceeded>() => terminalizer::stored_artifact_summary(run).await?,
        None => terminalizer::finalize_artifacts(run).await?,
    };

    let persisted_status: Option<String> = FlowRun::query()
        .filter(FlowRun::id.eq(run.id))
        .value(FlowRun::status)
        .await?;
    if persisted_status
        .as_deref()
        .is_some_and(|status| ["success", "error", "cancelled"].contains(&status))
    {
        tracing::error!(
            flow_id = %flow.id,
            run_id = run.id,
            error = %error,
            "Post-terminal flow run processing failed."
        );

        return Ok(());
    }

    let partial_output = result
        .as_ref()
        .and_then(|result| result.partial_output.clone())
        .filter(coerce::truthy);
    let error_output = partial_output
        .as_ref()
        .map(|partial| redact(run, sanitizer::clean_output(partial.clone(), flow)));
    let mut latest_action_logs = sanitizer::extract_action_logs(run, true).await?;
    if latest_action_logs.is_none() {
        latest_action_logs = result.as_ref().and_then(|result| result.action_logs.clone());
    }
    let latest_action_logs = latest_action_logs.or(action_logs);

    let mut attributes = TerminalAttributes {
        output: Some(error_output.clone()),
        action_logs: Some(latest_action_logs.map(|logs| redact(run, logs))),
        duration_ms: Some(Some(elapsed_ms(started))),
        legend: Some(terminalizer::redact_text(
            run,
            partial_output.as_ref().and_then(sanitizer::extract_legend),
        )),
        meta: Some(
            partial_output
                .as_ref()
                .and_then(sanitizer::extract_meta)
                .map(|meta| redact(run, meta)),
        ),
        internal_meta: Some(
            sanitizer::extract_internal_meta(result.as_ref().and_then(|result| result.internal_output.clone()))
                .map(|meta| redact(run, meta)),
        ),
        artifacts: Some(artifacts),
        ..TerminalAttributes::status("running")
    };
    let claims = result.map(|result| result.mailbox_claims).unwrap_or_default();

    if terminalizer::is_cancelled(run.id).await {
        attributes.status = "cancelled".to_owned();
        attributes.error_message = Some(Some(terminalizer::cancelled_message(run.id).await));
        attributes.console_logs = Some(Value::Array(console_logs));
        terminalizer::persist_running(run, attributes, &claims).await?;

        return Ok(());
    }

    let raw_message = error.to_string();
    let message = terminalizer::redact_text(run, Some(raw_message.clone())).unwrap_or(raw_message);
    tracing::error!(flow_id = %flow.id, run_id = run.id, "Flow run failed: {message}");
    attributes.status = "error".to_owned();
    attributes.error_message = Some(Some(message.clone()));
    console_logs.push(terminalizer::console_entry("error", &message));
    attributes.console_logs = Some(Value::Array(console_logs));

    let summary = error_output
        .filter(coerce::truthy)
        .unwrap_or_else(|| json!({ "error": message }));
    terminalizer::finish_execution(flow, run, attributes, &claims, summary).await?;

    Ok(())
}

fn redact(run: &FlowRun, value: Value) -> Value {
    serialization::redact_resolved_secrets(run, value)
}

fn elapsed_ms(started: Instant) -> i32 {
    i32::try_from(started.elapsed().as_millis()).unwrap_or(i32::MAX)
}
