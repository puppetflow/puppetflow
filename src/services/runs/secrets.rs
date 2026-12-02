use serde_json::Value;

use crate::models::FlowRun;
use crate::support::coerce;
use crate::support::crypt::SafeEncrypted;

/// The secrets resolved for the run so far, in the order they were recorded.
pub fn recorded(run: &FlowRun) -> Vec<String> {
    run.resolved_secrets
        .as_deref()
        .filter(|resolved| coerce::is_array(resolved))
        .and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|secret| secret.as_str().map(str::to_owned))
        .collect()
}

/// Adds `values` to the run's resolved secrets, keeping each secret once.
pub async fn remember(run: &mut FlowRun, values: impl IntoIterator<Item = String>) -> laravel::Result<()> {
    let current = recorded(run);
    let merged = unique(current.iter().cloned().chain(values));
    if merged == current && run.resolved_secrets.is_some() {
        return Ok(());
    }

    replace(run, Some(merged)).await
}

/// Stores `secrets` as the run's resolved secrets, or clears them with `None`.
pub async fn replace(run: &mut FlowRun, secrets: Option<Vec<String>>) -> laravel::Result<()> {
    let encrypted = match secrets {
        Some(secrets) => Some(SafeEncrypted::new(Value::from(secrets))?),
        None => None,
    };
    FlowRun::query()
        .filter(FlowRun::id.eq(run.id))
        .update()
        .resolved_secrets(encrypted.clone())
        .await?;
    run.resolved_secrets = encrypted.into();

    Ok(())
}

pub fn unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut unique: Vec<String> = Vec::new();
    for value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }

    unique
}
