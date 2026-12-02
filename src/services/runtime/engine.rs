use indexmap::IndexMap;
use laravel::process::ProcessResult;
use serde_json::{Value, json};

use crate::models::{Flow, FlowRun};
use crate::services::runs::processor;
use crate::services::runs::settings;
use crate::services::runtime::output::MailboxClaim;
use crate::services::runtime::runspace::{self, Runspace};
use crate::services::runtime::{environment, output, process, secrets};
use crate::services::storage::paths::RunPaths;
use crate::services::storage::{recordings, sniff};
use crate::services::variable::resolver::VarsEnvEntry;

/// What the runtime produced for a run, whether it succeeded or not.
#[derive(Clone, Debug, Default)]
pub struct ExecutionResult {
    pub output: Value,
    pub partial_output: Option<Value>,
    pub internal_output: Option<Value>,
    pub action_logs: Option<Value>,
    pub mailbox_claims: Vec<MailboxClaim>,
    pub execution_data: Value,
}

/// A failed execution, with whatever the runtime produced before failing.
#[derive(Debug)]
pub struct ExecutionFailure {
    pub error: laravel::Error,
    pub result: ExecutionResult,
}

/// Prepares the run's runspace, marks the run as running, runs the Node runtime and reads its results.
pub async fn execute(
    flow: &Flow,
    run: &mut FlowRun,
    console_logs: &mut Vec<Value>,
    vars_env: &IndexMap<String, VarsEnvEntry>,
    resolved_input: &Value,
) -> Result<ExecutionResult, ExecutionFailure> {
    let tag = format!("[flow:{}:{}]", flow.id, run.id);
    let mut runspace: Option<Runspace> = None;
    let mut partial_output = None;
    let mut internal_output = None;
    let mut action_logs = None;
    let mut mailbox_claims = Vec::new();

    let mut started = launch(flow, run, console_logs, vars_env, resolved_input, &tag, &mut runspace).await;

    let paths = RunPaths::new(flow, run.id);
    match &runspace {
        Some(prepared) => {
            let collected: laravel::Result<()> = async {
                secrets::merge(run, &prepared.files.runtime_secrets).await?;
                // Same pod, right after the process: the spilled files still exist and secrets are
                // merged so redaction is complete. Losing bodies must never fail the run itself.
                let preview = output::peek_internal_output(&prepared.files.internal_output).await;
                if let Err(error) = sniff::ingest(
                    run,
                    &prepared.directories["tmp"].join("sniff-bodies"),
                    preview.as_deref(),
                )
                .await
                {
                    laravel::report(error);
                }
                mailbox_claims = output::mailbox_claims(&prepared.files.mailbox_claims).await;
                runspace::persist_cookies(flow, run, prepared).await
            }
            .await;

            runspace::cleanup_inputs(&prepared.files);
            runspace::cleanup_sandbox(&prepared.sandbox);
            if let Err(error) = recordings::cleanup_incomplete_recording(&paths).await {
                laravel::report(error);
            }
            action_logs = output::action_logs(&prepared.files.action_logs).await;
            if started.is_err() {
                partial_output = output::output(&prepared.files.output).await;
                internal_output = output::internal_output(&prepared.files.internal_output).await;
                runspace::cleanup_all(&prepared.files);
            }
            if let Err(error) = collected {
                started = Err(error);
            }
        }
        None => {
            if let Err(error) = recordings::cleanup_incomplete_recording(&paths).await {
                laravel::report(error);
            }
        }
    }

    let process_result = match started {
        Ok(process) => process,
        Err(error) => {
            return Err(ExecutionFailure {
                error,
                result: ExecutionResult {
                    partial_output,
                    internal_output,
                    action_logs,
                    mailbox_claims,
                    execution_data: json!({ "tag": tag }),
                    ..ExecutionResult::default()
                },
            });
        }
    };
    let Some(prepared) = runspace else {
        unreachable!("a started runtime always has a runspace");
    };

    tracing::info!(
        exit_code = ?process_result.exit_code(),
        stdout_length = process_result.output().len(),
        stderr_length = process_result.error_output().len(),
        "{tag} Process finished"
    );
    let execution_data = execution_data(&process_result, &tag);
    if process_result.failed() {
        let partial_output = output::output(&prepared.files.output).await;
        let internal_output = output::internal_output(&prepared.files.internal_output).await;
        let error = output::process_failure(&process_result, &prepared.files, &tag, run).await;

        return Err(ExecutionFailure {
            error,
            result: ExecutionResult {
                partial_output,
                internal_output,
                action_logs,
                mailbox_claims,
                execution_data,
                ..ExecutionResult::default()
            },
        });
    }

    let output = output::successful_output(flow, run, &process_result, &prepared.files).await;
    let internal_output = output::internal_output(&prepared.files.internal_output).await;

    Ok(ExecutionResult {
        output,
        partial_output: None,
        internal_output,
        action_logs,
        mailbox_claims,
        execution_data,
    })
}

#[allow(clippy::too_many_arguments)]
async fn launch(
    flow: &Flow,
    run: &mut FlowRun,
    console_logs: &mut Vec<Value>,
    vars_env: &IndexMap<String, VarsEnvEntry>,
    resolved_input: &Value,
    tag: &str,
    runspace: &mut Option<Runspace>,
) -> laravel::Result<ProcessResult> {
    *runspace = Some(runspace::bootstrap(flow, run, resolved_input).await?);
    processor::mark_running(run).await?;
    let base_path = RunPaths::new(flow, run.id).absolute_run_path(true).await?;
    let prepared = runspace.as_mut().expect("the runspace was just bootstrapped");
    prepared.sandbox = runspace::bootstrap_sandbox(&base_path)?;

    let mut env = environment::build(
        flow,
        &prepared.files,
        &prepared.directories,
        Some(&mut *run),
        Some(&prepared.sandbox),
        None,
    )
    .await?;
    if !vars_env.is_empty() {
        env.insert("PUPPETFLOW_VARS_ENV".to_owned(), serde_json::to_string(vars_env)?);
    }
    let command = process::command(flow, &prepared.sandbox, true);
    tracing::info!("{tag} Executing: node -e <bootstrap>");
    let timeout_seconds = settings::timeout_seconds(flow).await?;

    process::run(
        flow,
        timeout_seconds,
        command,
        env,
        tag,
        run,
        console_logs,
        &prepared.files.runtime_secrets,
        true,
    )
    .await
}

fn execution_data(process: &ProcessResult, tag: &str) -> Value {
    json!({
        "tag": tag,
        "exit_code": process.exit_code(),
        "stdout_length": process.output().len(),
        "stderr_length": process.error_output().len(),
    })
}
