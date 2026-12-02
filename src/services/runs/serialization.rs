use std::collections::HashMap;

use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::models::{FlowRun, FlowTrigger, User};
use crate::support::{coerce, json as php_json};

pub const REDACTION_UNAVAILABLE: &str = "[REDACTION UNAVAILABLE]";
pub const REDACTED: &str = "[REDACTED]";

/// The fields of run lists that hydrate details on demand.
pub const LIST_COLUMNS: &[&str] = &[
    "id",
    "flow_id",
    "flow_version_id",
    "triggered_by",
    "trigger_id",
    "trigger_type",
    "status",
    "error_message",
    "duration_ms",
    "screenshots_count",
    "downloads_count",
    "has_recording",
    "recording_size_bytes",
    "screenshots_size_bytes",
    "downloads_size_bytes",
    "sniff_bodies_size_bytes",
    "flow_data_size_bytes",
    "console_logs_size_bytes",
    "storage_size_bytes",
    "legend",
    "meta",
    "resolved_secrets",
    "running_at",
    "cancellation_requested_at",
    "created_at",
    "updated_at",
];

/// Every run column except `internal_meta`, which is only served on demand.
pub const RUN_COLUMNS: &[&str] = &[
    "id",
    "flow_id",
    "flow_version_id",
    "triggered_by",
    "trigger_id",
    "trigger_type",
    "status",
    "input",
    "output",
    "error_message",
    "console_logs",
    "action_logs",
    "code_snapshot",
    "duration_ms",
    "screenshots_count",
    "downloads_count",
    "has_recording",
    "recording_size_bytes",
    "screenshots_size_bytes",
    "downloads_size_bytes",
    "sniff_bodies_size_bytes",
    "flow_data_size_bytes",
    "console_logs_size_bytes",
    "storage_size_bytes",
    "legend",
    "meta",
    "webhook_info",
    "action_results",
    "running_at",
    "cancellation_requested_at",
    "resolved_secrets",
    "runtime_wait_id",
    "runtime_validation_message",
    "runtime_waiting_at",
    "runtime_continue_requested_at",
    "runtime_consumed_wait_id",
    "runtime_consumed_at",
    "created_at",
    "updated_at",
];

const HIDDEN: &[&str] = &[
    "resolved_secrets",
    "console_logs",
    "action_logs",
    "code_snapshot",
    "internal_meta",
    "runtime_wait_id",
    "runtime_validation_message",
    "runtime_waiting_at",
    "runtime_continue_requested_at",
    "runtime_consumed_wait_id",
    "runtime_consumed_at",
    "is_production",
    "manual_run_score_audit",
    "proxy_snapshot",
];

const REDACTED_ATTRIBUTES: &[&str] = &[
    "input",
    "output",
    "console_logs",
    "action_logs",
    "code_snapshot",
    "error_message",
    "legend",
    "meta",
    "internal_meta",
    "webhook_info",
    "action_results",
];

/// How a run is projected for the client: the loaded columns, the hidden ones made visible and
/// the relations to load.
#[derive(Clone, Copy)]
pub struct Projection<'a> {
    pub columns: &'a [&'a str],
    pub visible: &'a [&'a str],
    pub include_internal_meta: bool,
    pub relations: bool,
}

impl<'a> Projection<'a> {
    pub const fn list(columns: &'a [&'a str]) -> Self {
        Self {
            columns,
            visible: &[],
            include_internal_meta: false,
            relations: true,
        }
    }

    pub const fn visible(mut self, visible: &'a [&'a str]) -> Self {
        self.visible = visible;
        self
    }

    pub const fn without_relations(mut self) -> Self {
        self.relations = false;
        self
    }

    pub const fn with_internal_meta(mut self) -> Self {
        self.include_internal_meta = true;
        self
    }
}

/// Runs as the client receives them: secrets redacted, with `triggered_by_user` and `trigger`.
pub async fn client_runs(runs: &[FlowRun], projection: Projection<'_>) -> laravel::Result<Vec<Value>> {
    let (users, triggers) = if projection.relations {
        relations(runs).await?
    } else {
        (HashMap::new(), HashMap::new())
    };

    Ok(runs
        .iter()
        .map(|run| {
            let mut array = client_array(run, projection);
            if projection.relations {
                let user = run.triggered_by.as_ref().and_then(|id| users.get(id));
                array.insert(
                    "triggered_by_user".to_owned(),
                    user.map_or(Value::Null, |user| json!({ "id": user.id, "name": user.name })),
                );
                let trigger = run.trigger_id.as_ref().and_then(|id| triggers.get(id));
                array.insert(
                    "trigger".to_owned(),
                    trigger.map_or(
                        Value::Null,
                        |trigger| json!({ "id": trigger.id, "type": trigger.kind, "label": trigger.label }),
                    ),
                );
            } else {
                array.insert("triggered_by_user".to_owned(), Value::Null);
            }

            Value::Object(array)
        })
        .collect())
}

pub async fn client_run(run: &FlowRun, projection: Projection<'_>) -> laravel::Result<Value> {
    Ok(client_runs(std::slice::from_ref(run), projection)
        .await?
        .pop()
        .unwrap_or(Value::Null))
}

/// The projected attributes of a run with its secrets redacted, without appended attributes.
pub fn client_array(run: &FlowRun, projection: Projection<'_>) -> Map<String, Value> {
    let mut array = Map::new();
    for column in projection.columns {
        if HIDDEN.contains(column) && !projection.visible.contains(column) {
            continue;
        }
        array.insert((*column).to_owned(), attribute(run, column));
    }
    if projection.include_internal_meta && projection.visible.contains(&"internal_meta") {
        array.insert("internal_meta".to_owned(), attribute(run, "internal_meta"));
    }
    redact_for_client(&mut array, run, projection.include_internal_meta);

    array
}

/// A run attribute as PHP serializes it.
pub fn attribute(run: &FlowRun, column: &str) -> Value {
    match column {
        "id" => run.id.into(),
        "flow_id" => run.flow_id.clone().into(),
        "flow_version_id" => run.flow_version_id.into(),
        "triggered_by" => run.triggered_by.clone().into(),
        "trigger_id" => run.trigger_id.clone().into(),
        "trigger_type" => run.trigger_type.clone().into(),
        "status" => run.status.clone().into(),
        "input" => strip_internal_fields(run.input.as_ref()),
        "output" => strip_internal_fields(run.output.as_ref()),
        "meta" => strip_internal_fields(run.meta.as_ref()),
        "error_message" => run.error_message.clone().into(),
        "console_logs" => run.console_logs.as_ref().cloned().unwrap_or(Value::Null),
        "action_logs" => run.action_logs.as_ref().cloned().unwrap_or(Value::Null),
        "code_snapshot" => run.code_snapshot.clone().into(),
        "internal_meta" => run.internal_meta.as_ref().cloned().unwrap_or(Value::Null),
        "duration_ms" => run.duration_ms.into(),
        "screenshots_count" => run.screenshots_count.into(),
        "downloads_count" => run.downloads_count.into(),
        "has_recording" => run.has_recording.into(),
        "recording_size_bytes" => run.recording_size_bytes.into(),
        "screenshots_size_bytes" => run.screenshots_size_bytes.into(),
        "downloads_size_bytes" => run.downloads_size_bytes.into(),
        "sniff_bodies_size_bytes" => run.sniff_bodies_size_bytes.into(),
        "flow_data_size_bytes" => run.flow_data_size_bytes.into(),
        "console_logs_size_bytes" => run.console_logs_size_bytes.into(),
        "storage_size_bytes" => run.storage_size_bytes.into(),
        "legend" => run.legend.clone().into(),
        "webhook_info" => run.webhook_info.as_ref().cloned().unwrap_or(Value::Null),
        "action_results" => run.action_results.as_ref().cloned().unwrap_or(Value::Null),
        "running_at" => date(run.running_at.as_ref()),
        "cancellation_requested_at" => date(run.cancellation_requested_at.as_ref()),
        "created_at" => date(run.created_at.as_ref()),
        "updated_at" => date(run.updated_at.as_ref()),
        "queue_index" => run.queue_index.into(),
        _ => Value::Null,
    }
}

pub fn date(value: Option<&Timestamp>) -> Value {
    value.map_or(Value::Null, |value| php_json::format(value).into())
}

/// Replaces the run's resolved secrets in the client attributes, and flags them as redacted.
pub fn redact_for_client(array: &mut Map<String, Value>, run: &FlowRun, include_internal_meta: bool) {
    let attributes: Vec<&str> = REDACTED_ATTRIBUTES
        .iter()
        .copied()
        .filter(|attribute| include_internal_meta || *attribute != "internal_meta")
        .filter(|attribute| array.contains_key(*attribute))
        .collect();

    array.insert("secrets_redacted".to_owned(), Value::Bool(true));

    let Some(secrets) = resolved_secret_values(run) else {
        for attribute in attributes {
            let value = array.remove(attribute).unwrap_or(Value::Null);
            array.insert(attribute.to_owned(), redaction_unavailable_value(value));
        }
        array.insert("error_message".to_owned(), REDACTION_UNAVAILABLE.into());

        return;
    };
    if secrets.is_empty() {
        return;
    }

    for attribute in attributes {
        if let Some(value) = array.get_mut(attribute) {
            *value = redact_value(std::mem::take(value), &secrets);
        }
    }
}

/// Replaces the run's resolved secrets in a value.
pub fn redact_resolved_secrets(run: &FlowRun, value: Value) -> Value {
    match resolved_secret_values(run) {
        None => redaction_unavailable_value(value),
        Some(secrets) if secrets.is_empty() => value,
        Some(secrets) => redact_value(value, &secrets),
    }
}

/// The non-empty resolved secrets of a run, longest first, or `None` when they are unreadable.
pub fn resolved_secret_values(run: &FlowRun) -> Option<Vec<String>> {
    let Some(resolved) = run.resolved_secrets.as_deref() else {
        return Some(Vec::new());
    };
    if !coerce::is_array(resolved) {
        return None;
    }

    let mut secrets: Vec<String> = coerce::array_values(resolved)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|secret| secret.as_str().filter(|secret| !secret.is_empty()))
        .map(str::to_owned)
        .collect();
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));

    Some(secrets)
}

pub fn redact_value(value: Value, secrets: &[String]) -> Value {
    match value {
        Value::String(text) => Value::String(replace_all(&text, secrets)),
        Value::Array(items) => Value::Array(items.into_iter().map(|item| redact_value(item, secrets)).collect()),
        Value::Object(map) => {
            let mut redacted = Map::new();
            for (key, item) in map {
                let mut redacted_key = replace_all(&key, secrets);
                if redacted.contains_key(&redacted_key) {
                    let base = redacted_key.clone();
                    let mut suffix = 2;
                    loop {
                        redacted_key = format!("{base}#{suffix}");
                        suffix += 1;
                        if !redacted.contains_key(&redacted_key) {
                            break;
                        }
                    }
                }
                redacted.insert(redacted_key, redact_value(item, secrets));
            }

            Value::Object(redacted)
        }
        other => other,
    }
}

/// `str_replace` with several needles: each secret is replaced in turn, in order.
pub fn replace_all(text: &str, secrets: &[String]) -> String {
    let mut text = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() && text.contains(secret.as_str()) {
            text = text.replace(secret.as_str(), REDACTED);
        }
    }

    text
}

pub fn redaction_unavailable_value(value: Value) -> Value {
    match value {
        Value::Null => Value::Null,
        Value::Array(_) => json!([REDACTION_UNAVAILABLE]),
        Value::Object(ref map) if coerce::is_list(&value) && !map.is_empty() => json!([REDACTION_UNAVAILABLE]),
        Value::Object(_) => json!({ "error": REDACTION_UNAVAILABLE }),
        _ => REDACTION_UNAVAILABLE.into(),
    }
}

/// Decoded JSON without the nodal editor's `__nodal_preview` entries, or `null` for a non-array.
pub fn strip_internal_fields(value: Option<&Value>) -> Value {
    match value {
        Some(value) if coerce::is_array(value) => strip(value.clone()),
        _ => Value::Null,
    }
}

fn strip(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(key, _)| key != "__nodal_preview")
                .map(|(key, item)| (key, strip_nested(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(strip_nested).collect()),
        other => other,
    }
}

fn strip_nested(value: Value) -> Value {
    if coerce::is_array(&value) { strip(value) } else { value }
}

async fn relations(runs: &[FlowRun]) -> laravel::Result<(HashMap<String, User>, HashMap<String, FlowTrigger>)> {
    let mut user_ids: Vec<String> = runs.iter().filter_map(|run| run.triggered_by.clone()).collect();
    user_ids.sort();
    user_ids.dedup();
    let mut trigger_ids: Vec<String> = runs.iter().filter_map(|run| run.trigger_id.clone()).collect();
    trigger_ids.sort();
    trigger_ids.dedup();

    let users = if user_ids.is_empty() {
        HashMap::new()
    } else {
        User::query()
            .filter(User::id.is_in(user_ids))
            .get()
            .await?
            .into_iter()
            .map(|user| (user.id.clone(), user))
            .collect()
    };
    let triggers = if trigger_ids.is_empty() {
        HashMap::new()
    } else {
        FlowTrigger::query()
            .filter(FlowTrigger::id.is_in(trigger_ids))
            .get()
            .await?
            .into_iter()
            .map(|trigger| (trigger.id.clone(), trigger))
            .collect()
    };

    Ok((users, triggers))
}
