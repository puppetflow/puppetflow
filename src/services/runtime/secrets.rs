use std::path::Path;

use serde_json::Value;

use crate::models::FlowRun;
use crate::services::runs::{secrets, serialization};
use crate::support::pinokio::PinokioConfig;

/// Records the secrets the runtime reported in its JSON-lines file as resolved secrets of the run.
pub async fn merge(run: &mut FlowRun, path: &Path) -> laravel::Result<()> {
    let Ok(content) = tokio::fs::read_to_string(path).await else {
        return Ok(());
    };
    let recorded: Vec<String> = content
        .split('\n')
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|value| value.as_str().filter(|value| !value.is_empty()).map(str::to_owned))
        .collect();
    if recorded.is_empty() {
        return Ok(());
    }

    let current = secrets::recorded(run);
    let merged = secrets::unique(current.iter().cloned().chain(recorded));
    if merged != current {
        secrets::replace(run, Some(merged)).await?;
    }

    Ok(())
}

/// The text with the run's resolved secrets and the browser service token replaced.
pub fn redact(run: &FlowRun, value: &str) -> String {
    let value = match serialization::redact_resolved_secrets(run, Value::String(value.to_owned())) {
        Value::String(redacted) => redacted,
        _ => value.to_owned(),
    };
    let token = PinokioConfig::current().token;

    if token.is_empty() {
        value
    } else {
        value.replace(&token, serialization::REDACTED)
    }
}
