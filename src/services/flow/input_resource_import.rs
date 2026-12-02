use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::models::{Flow, User, Workspace};
use crate::services::flow::authoring_resources::{self, ResourceQuery};

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\$\{(vars|channels|mailboxWatchers|aiModels|dataTables|mediaAssets)\.([a-zA-Z0-9_.-]+)\}$")
        .expect("valid regex")
});

struct Reference<'a> {
    namespace: &'a str,
    kind: &'static str,
    id: &'a str,
}

/// Replaces the resource references of imported inputs the user can't use with an empty reference
/// to the same namespace, such as `${channels}`.
pub async fn clear_unavailable(
    inputs: Option<&Map<String, Value>>,
    flow: &Flow,
    user: &User,
    workspace: &Workspace,
) -> laravel::Result<Option<Map<String, Value>>> {
    let Some(inputs) = inputs else {
        return Ok(None);
    };

    let mut ids_by_kind: HashMap<String, Vec<String>> = HashMap::new();
    for value in inputs.values() {
        collect_references(value, &mut ids_by_kind);
    }
    if ids_by_kind.is_empty() {
        return Ok(Some(inputs.clone()));
    }
    for ids in ids_by_kind.values_mut() {
        let mut seen = HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
    }

    let projected = authoring_resources::project(
        workspace,
        user,
        ResourceQuery {
            flow: Some(flow),
            kinds: Some(ids_by_kind.keys().cloned().collect()),
            ids_by_kind,
            ..ResourceQuery::default()
        },
    )
    .await?;
    let available: HashMap<&str, HashSet<String>> = projected
        .iter()
        .map(|(kind, resources)| {
            let ids = resources
                .iter()
                .filter_map(|resource| match resource.get("id") {
                    Some(Value::String(id)) => Some(id.clone()),
                    Some(Value::Number(id)) => Some(id.to_string()),
                    _ => None,
                })
                .collect();
            (*kind, ids)
        })
        .collect();

    Ok(Some(
        inputs
            .iter()
            .map(|(key, value)| (key.clone(), clear_unavailable_value(value, &available)))
            .collect(),
    ))
}

fn collect_references(value: &Value, ids_by_kind: &mut HashMap<String, Vec<String>>) {
    if let Some(reference) = reference(value) {
        ids_by_kind
            .entry(reference.kind.to_owned())
            .or_default()
            .push(reference.id.to_owned());
        return;
    }
    match value {
        Value::Array(items) => items.iter().for_each(|item| collect_references(item, ids_by_kind)),
        Value::Object(items) => items.values().for_each(|item| collect_references(item, ids_by_kind)),
        _ => {}
    }
}

fn clear_unavailable_value(value: &Value, available: &HashMap<&str, HashSet<String>>) -> Value {
    if let Some(reference) = reference(value) {
        let is_available = available
            .get(reference.kind)
            .is_some_and(|ids| ids.contains(reference.id));
        return if is_available {
            value.clone()
        } else {
            Value::String(format!("${{{}}}", reference.namespace))
        };
    }

    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| clear_unavailable_value(item, available))
                .collect(),
        ),
        Value::Object(items) => Value::Object(
            items
                .iter()
                .map(|(key, item)| (key.clone(), clear_unavailable_value(item, available)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn reference(value: &Value) -> Option<Reference<'_>> {
    let captures = REFERENCE.captures(value.as_str()?)?;
    let namespace = captures.get(1)?.as_str();
    let path = captures.get(2)?.as_str();
    // Variable references may target a nested path (${vars.<id>.path}); only the id has to exist.
    let id = if namespace == "vars" {
        path.split('.').next().unwrap_or(path)
    } else {
        path
    };
    let kind = match namespace {
        "vars" => "variables",
        "channels" => "notification_channels",
        "mailboxWatchers" => "mailbox_watchers",
        "aiModels" => "ai_models",
        "dataTables" => "data_tables",
        _ => "media_assets",
    };

    Some(Reference { namespace, kind, id })
}
