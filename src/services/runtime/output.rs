use std::collections::BTreeMap;
use std::path::Path;

use laravel::process::ProcessResult;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowRun};
use crate::services::runtime::runspace::RunspaceFiles;
use crate::services::runtime::secrets;
use crate::support::{assoc, coerce};

/// A message the runner claimed and must acknowledge once the run is persisted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxClaim {
    pub message_id: i64,
    pub claim_token: String,
}

/// The structured output file of the run, removed once read.
pub async fn output(path: &Path) -> Option<Value> {
    decode(consume(path, None).await)
}

/// The internal output (nodal previews), read with a byte ceiling so an oversized preview can't
/// exhaust the worker's memory. An oversized preview is replaced by a marker the editor surfaces.
pub async fn internal_output(path: &Path) -> Option<Value> {
    let max_bytes = internal_output_max_bytes();
    let json = consume(path, Some(max_bytes + 1)).await;
    if json.as_ref().is_some_and(|json| json.len() > max_bytes) {
        tracing::warn!(
            limit = max_bytes,
            "Runtime internal output omitted because it exceeded its byte limit."
        );

        return Some(json!({ "nodal_preview": { "omitted": { "reason": "size", "limit": max_bytes } } }));
    }

    decode(json)
}

/// The raw internal output, left in place; `None` when missing or above the ceiling.
pub async fn peek_internal_output(path: &Path) -> Option<String> {
    let max_bytes = internal_output_max_bytes();

    read(path, Some(max_bytes + 1))
        .await
        .filter(|json| json.len() <= max_bytes)
}

pub async fn action_logs(path: &Path) -> Option<Value> {
    output(path).await
}

/// The valid claims of the JSON-lines claims file, one per message.
pub async fn mailbox_claims(path: &Path) -> Vec<MailboxClaim> {
    let Ok(content) = tokio::fs::read_to_string(path).await else {
        return Vec::new();
    };
    let mut claims: BTreeMap<i64, (usize, MailboxClaim)> = BTreeMap::new();
    let mut order = 0;
    for line in content.split('\n').filter(|line| !line.is_empty()) {
        let Ok(claim) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let message_id = coerce::get(&claim, "message_id")
            .filter(|value| coerce::is_numeric(value))
            .and_then(coerce::to_int);
        let token = coerce::get_str(&claim, "claim_token");
        if let (Some(message_id), Some(token)) = (message_id, token)
            && message_id > 0
            && token.len() == 64
            && token.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            let position = claims.get(&message_id).map_or(order, |(position, _)| *position);
            claims.insert(
                message_id,
                (
                    position,
                    MailboxClaim {
                        message_id,
                        claim_token: token.to_owned(),
                    },
                ),
            );
            order += 1;
        }
    }

    let mut claims: Vec<(usize, MailboxClaim)> = claims.into_values().collect();
    claims.sort_by_key(|(position, _)| *position);

    claims.into_iter().map(|(_, claim)| claim).collect()
}

/// Logs a failed runtime process and returns the error to fail the run with.
pub async fn process_failure(
    process: &ProcessResult,
    files: &RunspaceFiles,
    tag: &str,
    run: &FlowRun,
) -> laravel::Error {
    let _ = tokio::fs::remove_file(&files.output).await;
    let stderr = secrets::redact(run, &process.error_output());
    let stdout = secrets::redact(run, &process.output());
    tracing::error!(
        exit_code = ?process.exit_code(),
        stderr = %stderr,
        stdout_tail = %tail(&stdout, 1000),
        "{tag} Process exited with error"
    );

    let error = error_file(&files.error).await;
    let user_error = error
        .as_ref()
        .and_then(|error| coerce::get_str(error, "simplified"))
        .map(|simplified| secrets::redact(run, simplified));
    let fullstack = error
        .as_ref()
        .and_then(|error| coerce::get_str(error, "fullstack"))
        .map(|stack| secrets::redact(run, stack));
    let message = match user_error.as_deref() {
        Some(user_error) if !user_error.is_empty() && user_error != "0" => user_error.to_owned(),
        _ => format!("Puppeteer run failed: {stderr}"),
    };
    let error_file_exists = tokio::fs::try_exists(&files.error).await.unwrap_or(false);
    tracing::error!(
        error_file_exists,
        user_error = ?user_error,
        fullstack = ?fullstack,
        thrown_message = %message,
        "{tag} Error details"
    );
    let _ = tokio::fs::remove_file(&files.error).await;

    laravel::Error::msg(message)
}

/// The output of a successful run: the structured output, plus the raw stdout when the flow keeps it.
pub async fn successful_output(flow: &Flow, run: &FlowRun, process: &ProcessResult, files: &RunspaceFiles) -> Value {
    let _ = tokio::fs::remove_file(&files.error).await;
    let raw_output = secrets::redact(run, &process.output()).trim().to_owned();
    let mut response = match output(&files.output).await {
        Some(Value::Object(map)) => map,
        Some(Value::Array(items)) => items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        _ => serde_json::Map::new(),
    };
    if flow.include_raw_output && !raw_output.is_empty() {
        response.insert("$raw_output".to_owned(), Value::String(raw_output.clone()));
    }

    if !response.is_empty() {
        Value::Object(response)
    } else if flow.include_raw_output {
        json!({ "$raw_output": raw_output })
    } else {
        json!([])
    }
}

fn internal_output_max_bytes() -> usize {
    usize::try_from(
        laravel::config()
            .section::<Puppetflow>()
            .runner_internal_output_max_bytes
            .max(1),
    )
    .unwrap_or(1)
}

async fn read(path: &Path, length: Option<usize>) -> Option<String> {
    let mut file = tokio::fs::File::open(path).await.ok()?;
    let mut bytes = Vec::new();
    match length {
        Some(length) => {
            file.take(length as u64).read_to_end(&mut bytes).await.ok()?;
        }
        None => {
            file.read_to_end(&mut bytes).await.ok()?;
        }
    }

    Some(String::from_utf8_lossy(&bytes).into_owned())
}

async fn consume(path: &Path, length: Option<usize>) -> Option<String> {
    let json = read(path, length).await;
    let _ = tokio::fs::remove_file(path).await;

    json
}

fn decode(json: Option<String>) -> Option<Value> {
    json.and_then(|json| serde_json::from_str::<Value>(&json).ok())
        .filter(coerce::is_array)
        .map(assoc::php_roundtrip)
}

async fn error_file(path: &Path) -> Option<Value> {
    let raw = tokio::fs::read_to_string(path).await.ok()?;

    serde_json::from_str::<Value>(raw.trim()).ok().filter(coerce::is_array)
}

fn tail(text: &str, length: usize) -> &str {
    if text.len() <= length {
        return text;
    }
    let mut start = text.len() - length;
    while !text.is_char_boundary(start) {
        start += 1;
    }

    &text[start..]
}
