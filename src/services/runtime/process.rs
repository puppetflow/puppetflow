use std::path::Path;
use std::time::{Duration, Instant};

use laravel::cache;
use laravel::console::Signal;
use laravel::prelude::*;
use laravel::process::{OutputKind, Process, ProcessResult, RunningProcess};
use laravel::stream::StreamExt;
use laravel::task;
use serde_json::{Value, json};

use crate::models::{Flow, FlowRun};
use crate::services::runs::terminalizer;
use crate::services::runtime::environment::Environment;
use crate::services::runtime::secrets;
use crate::services::storage::paths;
use crate::support::coerce;

const CONSOLE_MESSAGE_PREFIX: &str = "__NOP_CONSOLE__";
const SIGKILL: i32 = 9;

/// Runs the runtime process, recording its output lines as console logs (flushed to the run about
/// once a second) until it exits, times out, or the run is cancelled.
#[allow(clippy::too_many_arguments)]
pub async fn run(
    flow: &Flow,
    timeout_seconds: i64,
    command: Vec<String>,
    env: Environment,
    tag: &str,
    run: &mut FlowRun,
    console_logs: &mut Vec<Value>,
    runtime_secrets_path: &Path,
    cancellable: bool,
) -> laravel::Result<ProcessResult> {
    let timeout = u64::try_from(timeout_seconds.max(0)).unwrap_or_default();
    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout);
    let mut last_flush = started;
    let mut last_flushed_count = console_logs.len();
    let mut last_cancellation_check: Option<Instant> = None;
    let mut recorder = Recorder {
        tag,
        run,
        console_logs,
        secrets_path: runtime_secrets_path,
        stdout: Vec::new(),
        stderr: Vec::new(),
    };

    let mut process = Process::new(command)
        .path(paths::absolute_user_path(&flow.owner_id, true).await?)
        .timeout((timeout_seconds + 30).seconds())
        .without_inheriting_env()
        .envs(env)
        .start()?;
    let mut chunks = process.chunks();
    let mut output_open = true;

    let stopped: laravel::Result<Option<String>> = loop {
        if output_open {
            task::select! {
                chunk = chunks.next() => match chunk {
                    Some(chunk) => recorder.consume(chunk.kind(), chunk.bytes()).await?,
                    None => output_open = false,
                },
                () = task::sleep(250.milliseconds()) => {}
            }
        } else if process.running() {
            task::sleep(250.milliseconds()).await;
        }
        if !output_open && !process.running() {
            break Ok(None);
        }

        let now = Instant::now();
        if now.duration_since(last_flush) >= Duration::from_secs(1) && recorder.console_logs.len() != last_flushed_count
        {
            FlowRun::query()
                .filter(FlowRun::id.eq(recorder.run.id))
                .update()
                .console_logs(Some(Value::Array(recorder.console_logs.clone())))
                .await?;
            recorder.run.console_logs = Some(Value::Array(recorder.console_logs.clone())).into();
            last_flush = now;
            last_flushed_count = recorder.console_logs.len();
        }
        if now >= deadline {
            break Ok(Some(format!("Timeout reached ({timeout_seconds}s)")));
        }
        if cancellable
            && last_cancellation_check.is_none_or(|checked| now.duration_since(checked) >= Duration::from_millis(250))
        {
            last_cancellation_check = Some(now);
            if terminalizer::is_cancelled(recorder.run.id).await {
                break Ok(Some("Cancellation detected".to_owned()));
            }
        }
    };

    let result = match stopped {
        Err(error) => Err(error),
        Ok(None) => process.wait().await,
        Ok(Some(reason)) => {
            let timed_out = reason.starts_with("Timeout");
            let kill_reason = if timed_out {
                "Timeout grace period expired"
            } else {
                "Grace period expired"
            };
            terminate(process, tag, &reason, kill_reason).await;
            let message = if timed_out {
                format!("Flow run timed out after {timeout_seconds} seconds.")
            } else {
                match cache::get::<Value>(&format!("flow_run_killed_by:{}", recorder.run.id))
                    .await
                    .ok()
                    .flatten()
                    .as_ref()
                    .and_then(coerce::scalar_string)
                {
                    Some(by) => format!("Cancelled by user {by}."),
                    None => "Cancelled by user.".to_owned(),
                }
            };
            Err(laravel::Error::msg(message))
        }
    };

    while let Some(chunk) = chunks.next().await {
        recorder.consume(chunk.kind(), chunk.bytes()).await?;
    }
    recorder.flush(OutputKind::Stdout).await?;
    recorder.flush(OutputKind::Stderr).await?;

    result
}

/// The `node -e` command that boots the sandboxed runtime of the flow.
pub fn command(flow: &Flow, sandbox: &Path, quiet: bool) -> Vec<String> {
    let id = add_slashes(&flow.id);
    let sandbox = sandbox.to_string_lossy().replace('\'', "\\'");
    let bootstrap = format!("require('{sandbox}/src/run.js')('{sandbox}', '{id}', {quiet});");

    vec!["node".to_owned(), "-e".to_owned(), bootstrap]
}

struct Recorder<'a> {
    tag: &'a str,
    run: &'a mut FlowRun,
    console_logs: &'a mut Vec<Value>,
    secrets_path: &'a Path,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Recorder<'_> {
    async fn consume(&mut self, kind: OutputKind, bytes: &[u8]) -> laravel::Result<()> {
        self.carry(kind).extend_from_slice(bytes);
        while let Some(newline) = self.carry(kind).iter().position(|byte| *byte == b'\n') {
            let mut line: Vec<u8> = self.carry(kind).drain(..=newline).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            self.record(kind, &String::from_utf8_lossy(&line)).await?;
        }

        Ok(())
    }

    async fn flush(&mut self, kind: OutputKind) -> laravel::Result<()> {
        let mut line = std::mem::take(self.carry(kind));
        if line.is_empty() {
            return Ok(());
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }

        self.record(kind, &String::from_utf8_lossy(&line)).await
    }

    fn carry(&mut self, kind: OutputKind) -> &mut Vec<u8> {
        match kind {
            OutputKind::Stderr => &mut self.stderr,
            _ => &mut self.stdout,
        }
    }

    async fn record(&mut self, kind: OutputKind, line: &str) -> laravel::Result<()> {
        if line.is_empty() {
            return Ok(());
        }
        let (level, mut line) = if matches!(kind, OutputKind::Stderr) {
            ("warn", line.to_owned())
        } else if let Some(rest) = line.strip_prefix("[DEBUG] ") {
            ("debug", rest.to_owned())
        } else if let Some(rest) = line.strip_prefix("[INFO] ") {
            ("info", rest.to_owned())
        } else if let Some(rest) = line.strip_prefix("[WARN] ") {
            ("warn", rest.to_owned())
        } else if let Some(rest) = line.strip_prefix("[ERROR] ") {
            ("error", rest.to_owned())
        } else {
            ("info", line.to_owned())
        };

        if let Some(encoded) = line.strip_prefix(CONSOLE_MESSAGE_PREFIX)
            && let Ok(Value::String(decoded)) = serde_json::from_str::<Value>(encoded)
        {
            line = decoded;
        }

        secrets::merge(self.run, self.secrets_path).await?;
        let line = secrets::redact(self.run, &line);
        let tag = self.tag;
        match level {
            "debug" => tracing::debug!("{tag} {line}"),
            "warn" => tracing::warn!("{tag} {line}"),
            "error" => tracing::error!("{tag} {line}"),
            _ => tracing::info!("{tag} {line}"),
        }

        self.console_logs.push(json!({
            "level": level,
            "message": line,
            "ts": crate::support::json::format(&laravel::now().timestamp()),
        }));

        Ok(())
    }
}

async fn terminate(process: RunningProcess, tag: &str, reason: &str, kill_reason: &str) {
    let id = process.id().map(|id| id.to_string()).unwrap_or_default();
    tracing::info!("{tag} {reason}, sending SIGTERM to process {id}");
    // Only the runtime itself may receive SIGTERM: it stops ffmpeg and the browser on its own to
    // finalize the recording, which a process group signal would cut short.
    let terminated = !id.is_empty()
        && laravel::process::run(["kill", "-TERM", id.as_str()])
            .await
            .is_ok_and(|result| result.successful());
    if !terminated {
        let _ = process.signal(Signal::Terminate);
    }
    wait_while_running(&process, Duration::from_secs(20), 500.milliseconds()).await;
    if process.running() {
        tracing::info!("{tag} {kill_reason}, sending SIGKILL to process {id}");
        let _ = process.signal(Signal::Unix(SIGKILL));
        wait_while_running(&process, Duration::from_secs(5), 100.milliseconds()).await;
    }
}

async fn wait_while_running(process: &RunningProcess, limit: Duration, interval: laravel::time::Span) {
    let deadline = Instant::now() + limit;
    while process.running() && Instant::now() < deadline {
        task::sleep(interval).await;
    }
}

fn add_slashes(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\'' | '"' | '\\' => {
                escaped.push('\\');
                escaped.push(character);
            }
            '\0' => escaped.push_str("\\0"),
            _ => escaped.push(character),
        }
    }

    escaped
}
