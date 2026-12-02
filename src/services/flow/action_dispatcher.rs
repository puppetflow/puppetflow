use hmac::{Hmac, KeyInit, Mac};
use laravel::db::{self, col};
use laravel::http::client::reqwest::Url;
use laravel::prelude::*;
use serde_json::{Map, Value, json};
use sha2::Sha256;

use crate::models::{Flow, FlowAction, FlowRun, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::services::integration::http::pinned;
use crate::services::runs::serialization::redact_resolved_secrets;
use crate::services::security::public_http_target_guard;
use crate::support::json::format as iso_datetime;
use crate::support::json_column::{self, JsonText};

const FORBIDDEN_HEADERS: [&str; 5] = [
    "connection",
    "content-length",
    "host",
    "proxy-authorization",
    "transfer-encoding",
];

/// Fires the flow's active actions the run's triggering user may use, then records their results
/// on the run.
pub async fn dispatch_actions(flow: &Flow, run: &mut FlowRun) -> laravel::Result<()> {
    let Some(triggered_by) = run.triggered_by.clone() else {
        return Ok(());
    };
    let Some(user) = User::find(&triggered_by).await? else {
        return Ok(());
    };

    let context = AuthorizationContext::for_workspace(&user, &flow.workspace_id).await?;
    let actions = FlowAction::query()
        .join("flows", col("flows.id").eq(col("flow_actions.flow_id")))
        .filter(col("flow_actions.flow_id").eq(flow.id.as_str()))
        .filter(col("flow_actions.is_active").eq(true))
        .filter(shared_use(
            &context,
            &SharedColumns::of("flow_actions")
                .workspace("flows.workspace_id")
                .owner("flow_actions.user_id")
                .scope("flow_actions.scope")
                .team("flow_actions.team_id"),
        ))
        .get()
        .await?;
    if actions.is_empty() {
        return Ok(());
    }

    let mut results = Vec::new();
    let mut triggered_ids = Vec::new();
    for action in &actions {
        if run.status == "error" && !action.fire_on_error {
            continue;
        }
        results.push(execute(action, flow, run).await);
        triggered_ids.push(action.id.clone());
    }

    if !triggered_ids.is_empty() {
        FlowAction::query()
            .filter(FlowAction::id.is_in(&triggered_ids))
            .update_values(db::values! { last_triggered_at: Some(laravel::now().timestamp()) })
            .await?;
    }
    if !results.is_empty() {
        let redacted = redact_resolved_secrets(run, Value::Array(results));
        json_column::update(run, |run| run.action_results = JsonText(Some(redacted))).await?;
    }

    Ok(())
}

async fn execute(action: &FlowAction, flow: &Flow, run: &FlowRun) -> Value {
    let mut result = Map::from_iter([
        ("action_id".to_owned(), json!(action.id)),
        ("type".to_owned(), json!(action.kind)),
        ("label".to_owned(), json!(action.label)),
    ]);
    result.extend(execute_webhook(action, flow, run).await);

    Value::Object(result)
}

async fn execute_webhook(action: &FlowAction, flow: &Flow, run: &FlowRun) -> Map<String, Value> {
    let config = action
        .config
        .as_deref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let Some(url) = config.get("url").and_then(Value::as_str).filter(|url| !url.is_empty()) else {
        return Map::from_iter([
            ("success".to_owned(), json!(false)),
            ("error".to_owned(), json!("No URL configured")),
        ]);
    };

    let mut output = run.output.as_ref().cloned().unwrap_or(Value::Null);
    if let Some(Value::Object(mut artifacts)) = output.get("$artifacts").cloned() {
        let shown = |own: Option<bool>, flow_default: bool| own.unwrap_or(flow_default);
        if !shown(action.export_artifacts_screenshots, flow.export_artifacts_screenshots) {
            artifacts.remove("screenshots");
        }
        if !shown(action.export_artifacts_downloads, flow.export_artifacts_downloads) {
            artifacts.remove("downloads");
        }
        if !shown(action.export_artifacts_recording, flow.export_artifacts_recording) {
            artifacts.remove("recording");
        }
        if let Some(output) = output.as_object_mut() {
            if artifacts.is_empty() {
                output.remove("$artifacts");
            } else {
                output.insert("$artifacts".to_owned(), Value::Object(artifacts));
            }
        }
    }

    let payload = json!({
        "flow_id": flow.id,
        "run_id": run.id,
        "status": run.status,
        "output": redact_resolved_secrets(run, output),
        "error_message": redact_resolved_secrets(run, json!(run.error_message)),
    });
    let credentials = credential_values(&config, url);

    match send(url, &config, &payload).await {
        Ok(response) => {
            let status = response.status().as_u16();
            if response.failed() {
                tracing::warn!("Action webhook failed for flow {}: HTTP {status}", flow.id);
            }
            Map::from_iter([
                ("success".to_owned(), json!(response.successful())),
                ("status".to_owned(), json!(status)),
                ("sent_at".to_owned(), json!(sent_at())),
            ])
        }
        Err(error) => {
            let message = error.to_string();
            let redacted = match redact_resolved_secrets(run, json!(message)) {
                Value::String(redacted) => redacted,
                _ => message,
            };
            let error = redact(&redacted, &credentials);
            tracing::error!("Action webhook error for flow {}: {error}", flow.id);
            Map::from_iter([
                ("success".to_owned(), json!(false)),
                ("error".to_owned(), json!(error)),
                ("sent_at".to_owned(), json!(sent_at())),
            ])
        }
    }
}

async fn send(
    url: &str,
    config: &Map<String, Value>,
    payload: &Value,
) -> laravel::Result<laravel::http::client::Response> {
    let target = public_http_target_guard::request_options(url, false, false)
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;
    let body = php_json_encode(payload);
    let mut request = pinned(target).timeout(30.seconds());

    if let Some(secret) = config
        .get("secret")
        .and_then(Value::as_str)
        .filter(|secret| !secret.is_empty())
    {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
            .map_err(|error| laravel::Error::msg(error.to_string()))?;
        mac.update(body.as_bytes());
        request = request.header("X-Webhook-Signature", hex::encode(mac.finalize().into_bytes()));
    }
    for header in config.get("headers").and_then(Value::as_array).into_iter().flatten() {
        let (Some(key), Some(value)) = (
            header.get("key").and_then(Value::as_str),
            header.get("value").and_then(Value::as_str),
        ) else {
            continue;
        };
        if !key.is_empty() && !FORBIDDEN_HEADERS.contains(&key.to_lowercase().as_str()) {
            request = request.header(key, value);
        }
    }

    Ok(request.post(url).body(body, "application/json").await?)
}

fn credential_values(config: &Map<String, Value>, url: &str) -> Vec<String> {
    let mut values = vec![Some(url.to_owned())];
    values.push(config.get("secret").and_then(Value::as_str).map(str::to_owned));
    if let Ok(parsed) = Url::parse(url) {
        values.push(Some(parsed.username().to_owned()));
        values.push(parsed.password().map(str::to_owned));
        values.extend(parsed.query_pairs().map(|(_, value)| Some(value.into_owned())));
    }
    for header in config.get("headers").and_then(Value::as_array).into_iter().flatten() {
        values.push(header.get("value").and_then(Value::as_str).map(str::to_owned));
    }

    let mut values: Vec<String> = values.into_iter().flatten().filter(|value| !value.is_empty()).collect();
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));
    let mut unique = Vec::new();
    for value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }

    unique
}

fn redact(value: &str, credentials: &[String]) -> String {
    credentials.iter().fold(value.to_owned(), |value, credential| {
        value.replace(credential, "[REDACTED]")
    })
}

fn sent_at() -> String {
    iso_datetime(&laravel::now().timestamp())
}

/// The webhook body and its signature use PHP's default JSON encoding, which escapes slashes and
/// non-ASCII characters, so receivers verifying signatures keep working.
fn php_json_encode(value: &Value) -> String {
    let encoded = value.to_string();
    let mut output = String::with_capacity(encoded.len());
    for character in encoded.chars() {
        match character {
            '/' => output.push_str("\\/"),
            character if character.is_ascii() => output.push(character),
            character => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    output.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }

    output
}
