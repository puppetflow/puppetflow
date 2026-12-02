use std::collections::HashSet;
use std::path::Path;

use laravel::db::{self, col, values};

use crate::models::FlowRun;

pub const TABLE: &str = "flow_run_sniff_bodies";

const REDACTION_UNAVAILABLE: &str = "[REDACTION UNAVAILABLE]";

/// Imports, redacted, the network capture bodies the runtime spilled to `directory`, then removes
/// every file. Only bodies the nodal preview references are kept, since the preview can't show others.
pub async fn ingest(run: &FlowRun, directory: &Path, preview_json: Option<&str>) -> laravel::Result<()> {
    let referenced = referenced_capture_ids(preview_json.unwrap_or_default());
    let secrets = resolved_secrets(run);

    let Ok(entries) = std::fs::read_dir(directory) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(capture_id) = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.starts_with('.'))
            .and_then(|name| name.strip_suffix(".body"))
            .map(str::to_owned)
        else {
            continue;
        };

        let is_regular = entry.file_type().is_ok_and(|file_type| file_type.is_file());
        if referenced.contains(&capture_id)
            && is_regular
            && let Ok(raw) = std::fs::read(&path)
        {
            let raw = String::from_utf8_lossy(&raw).replace('\0', "");
            let content = match &secrets {
                Some(secrets) => redact(&raw, secrets),
                None => REDACTION_UNAVAILABLE.to_owned(),
            };
            db::table(TABLE)
                .upsert(
                    [values! {
                        flow_run_id: run.id,
                        capture_id: &capture_id,
                        content: content,
                        created_at: laravel::now().timestamp(),
                    }],
                    ["flow_run_id", "capture_id"],
                    ["content"],
                )
                .await?;
        }
        let _ = std::fs::remove_file(&path);
    }

    Ok(())
}

pub async fn read(run_id: i64, capture_id: &str) -> laravel::Result<Option<String>> {
    db::table(TABLE)
        .filter(col("flow_run_id").eq(run_id) & col("capture_id").eq(capture_id))
        .value("content")
        .await
}

pub async fn total_bytes(run_id: i64) -> laravel::Result<i64> {
    let total: Option<i64> = db::table(TABLE)
        .filter(col("flow_run_id").eq(run_id))
        .sum(db::raw!("length(content)"))
        .await?;

    Ok(total.unwrap_or(0))
}

fn referenced_capture_ids(preview_json: &str) -> HashSet<String> {
    const KEY: &str = "\"captureId\":";
    let mut ids = HashSet::new();
    let mut rest = preview_json;

    while let Some(index) = rest.find(KEY) {
        rest = &rest[index + KEY.len()..];
        let candidate = rest.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
        if let Some(value) = candidate.strip_prefix('"')
            && let Some(id) = value.get(..32)
            && value[32..].starts_with('"')
            && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            ids.insert(id.to_owned());
        }
    }

    ids
}

/// The run's resolved secret values, longest first, or `None` when they aren't readable.
fn resolved_secrets(run: &FlowRun) -> Option<Vec<String>> {
    let Some(secrets) = run.resolved_secrets.as_ref() else {
        return Some(Vec::new());
    };
    let mut values: Vec<String> = match &**secrets {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str())
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
        serde_json::Value::Object(map) => map
            .values()
            .filter_map(|item| item.as_str())
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
        serde_json::Value::Null => Vec::new(),
        _ => return None,
    };
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));

    Some(values)
}

fn redact(value: &str, secrets: &[String]) -> String {
    secrets.iter().fold(value.to_owned(), |value, secret| {
        value.replace(secret.as_str(), "[REDACTED]")
    })
}
