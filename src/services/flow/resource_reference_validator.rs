use std::collections::{HashMap, HashSet};

use laravel::validation::InvalidInput;
use serde_json::Value;

use crate::models::{Flow, User, Workspace};
use crate::services::flow::authoring_resources::{self, ResourceQuery};
use crate::services::flow::nodal_catalog;

struct ResourceField {
    input: String,
    kind: &'static str,
    path: Vec<String>,
}

/// Rejects graphs whose nodes reference resources, snippets or variables the user can't use, or
/// that lack the capability the node needs.
pub async fn validate(graph: &Value, user: &User, workspace: &Workspace, flow: Option<&Flow>) -> laravel::Result<()> {
    let catalog: HashMap<&str, &Value> = nodal_catalog::entries("flow")?
        .iter()
        .filter_map(|entry| Some((entry.get("name")?.as_str()?, entry)))
        .collect();
    let nodes = graph_nodes(graph);

    let mut ids_by_kind: HashMap<String, Vec<String>> = HashMap::new();
    for node in active_nodes(&nodes) {
        let Some(name) = node.get("name").and_then(Value::as_str) else {
            continue;
        };
        if let Some(snippet_id) = name.strip_prefix("$$") {
            push_unique(&mut ids_by_kind, "snippets", snippet_id.to_owned());
            continue;
        }
        let values = node_values(node);
        for field in resource_fields(name, catalog.get(name).copied()) {
            if let Some(resource_id) = fixed_value(&values, &field.path).as_ref().and_then(Value::as_str)
                && !resource_id.is_empty()
            {
                push_unique(
                    &mut ids_by_kind,
                    field.kind,
                    lookup_id(field.kind, resource_id).to_owned(),
                );
            }
        }
    }
    if ids_by_kind.is_empty() {
        return Ok(());
    }

    let resources = authoring_resources::project(
        workspace,
        user,
        ResourceQuery {
            flow,
            kinds: Some(ids_by_kind.keys().cloned().collect()),
            ids_by_kind,
            ..Default::default()
        },
    )
    .await?;
    let ids: HashMap<&str, HashSet<&str>> = resources
        .iter()
        .map(|(kind, items)| {
            (
                *kind,
                items
                    .iter()
                    .filter_map(|item| item.get("id").and_then(Value::as_str))
                    .collect(),
            )
        })
        .collect();

    for node in active_nodes(&nodes) {
        let Some(name) = node.get("name").and_then(Value::as_str) else {
            continue;
        };
        if name.starts_with("$$") {
            validate_snippet_node(
                node,
                name,
                resources.get("snippets").map(Vec::as_slice).unwrap_or_default(),
            )?;
            continue;
        }
        let values = node_values(node);
        for field in resource_fields(name, catalog.get(name).copied()) {
            let value = fixed_value(&values, &field.path);
            let Some(resource_id) = value.as_ref().and_then(Value::as_str) else {
                continue;
            };
            let lookup = lookup_id(field.kind, resource_id);
            if !resource_id.is_empty()
                && (lookup.is_empty() || !ids.get(field.kind).is_some_and(|ids| ids.contains(lookup)))
            {
                let label = if field.kind == "variables" {
                    "variable"
                } else {
                    field.input.as_str()
                };
                return Err(invalid(format!("{name} references an unavailable {label} resource.")));
            }
            if !lookup.is_empty() {
                validate_capability(
                    name,
                    &field.input,
                    lookup,
                    resources.get(field.kind).map(Vec::as_slice).unwrap_or_default(),
                )?;
            }
        }
    }

    Ok(())
}

fn graph_nodes(graph: &Value) -> Vec<&Value> {
    match graph.get("nodes") {
        Some(Value::Array(nodes)) => nodes.iter().collect(),
        Some(Value::Object(nodes)) => nodes.values().collect(),
        _ => Vec::new(),
    }
}

fn active_nodes<'a>(nodes: &'a [&'a Value]) -> impl Iterator<Item = &'a Value> {
    nodes
        .iter()
        .copied()
        .filter(|node| node.is_object() && !node.get("deactivated").is_some_and(is_truthy))
}

fn node_values(node: &Value) -> serde_json::Map<String, Value> {
    node.get("values")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn push_unique(ids_by_kind: &mut HashMap<String, Vec<String>>, kind: &str, id: String) {
    let ids = ids_by_kind.entry(kind.to_owned()).or_default();
    if !ids.contains(&id) {
        ids.push(id);
    }
}

fn lookup_id<'a>(kind: &str, resource_id: &'a str) -> &'a str {
    if kind == "variables" {
        resource_id.split('.').next().unwrap_or_default()
    } else {
        resource_id
    }
}

fn resource_fields(node_name: &str, entry: Option<&Value>) -> Vec<ResourceField> {
    let Some(fields) = entry
        .and_then(|entry| entry.get("parameterFields"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };

    fields
        .iter()
        .filter(|field| field.is_object())
        .filter_map(|field| resource_field(node_name, field))
        .collect()
}

fn resource_field(node_name: &str, field: &Value) -> Option<ResourceField> {
    let input = field
        .get("input")
        .and_then(Value::as_str)
        .or_else(|| field.get("valueType").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    let path: Vec<String> = field
        .get("path")
        .and_then(Value::as_array)
        .map(|path| path.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let is_variable = (matches!(node_name, "$vars" | "$totp") && path == ["variableId"])
        || (node_name == "$mcpClientTool" && path == ["credentialId"]);
    let kind = if is_variable {
        Some("variables")
    } else {
        match input.as_str() {
            "channel" => Some("notification_channels"),
            "mailbox-watcher" => Some("mailbox_watchers"),
            "ai-model" | "ai-vision-model" => Some("ai_models"),
            "data-table" => Some("data_tables"),
            "media" => Some("media_assets"),
            _ => None,
        }
    }?;

    (!path.is_empty()).then_some(ResourceField { input, kind, path })
}

fn validate_snippet_node(node: &Value, name: &str, snippets: &[Value]) -> laravel::Result<()> {
    let Some(snippet) = snippets.iter().find(|candidate| {
        candidate
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| format!("$${id}") == name)
    }) else {
        return Err(invalid(format!("{name} is not an available published snippet.")));
    };

    let arguments: Vec<String> = snippet
        .get("args")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .split(',')
        .map(|argument| argument.trim().to_owned())
        .filter(|argument| !argument.is_empty() && argument != "0")
        .collect();
    let values = node_values(node);
    let explicit: Vec<String> = node
        .get("callArguments")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default();
    let call_arguments: Vec<String> = if explicit.is_empty() {
        values
            .keys()
            .filter(|key| key.as_str() != "__runOutputKey")
            .cloned()
            .collect()
    } else {
        explicit
    };
    if call_arguments != arguments {
        return Err(invalid(format!("{name} must use its published argument list.")));
    }

    for argument in &arguments {
        if !has_value(values.get(argument)) {
            return Err(invalid(format!("{name} requires the {argument} argument.")));
        }
    }

    Ok(())
}

/// The literal value at `path` inside a node's parameter values, or `None` when any step of the
/// path is an expression.
pub fn fixed_value(values: &serde_json::Map<String, Value>, path: &[String]) -> Option<Value> {
    let mut current = values.get(path.first()?)?.clone();
    for segment in &path[1..] {
        let Value::Object(object) = &current else {
            return None;
        };
        match object.get("mode").and_then(Value::as_str) {
            Some("object") => {
                if object.get("inputMode").and_then(Value::as_str) == Some("json") {
                    if object.get("jsonMode").and_then(Value::as_str) == Some("expression") {
                        return None;
                    }
                    let decoded: Option<Value> = object
                        .get("value")
                        .and_then(Value::as_str)
                        .and_then(|value| serde_json::from_str(value).ok());
                    current = decoded.as_ref().and_then(|decoded| php_index(decoded, segment))?;
                    continue;
                }
                let field = object.get("fields").and_then(Value::as_array).and_then(|fields| {
                    fields
                        .iter()
                        .find(|candidate| candidate.get("key").and_then(Value::as_str) == Some(segment))
                });
                current = field.and_then(|field| field.get("value")).cloned()?;
            }
            Some("expression") => return None,
            _ => current = object.get(segment.as_str()).cloned()?,
        }
    }

    if let Value::Object(object) = &current
        && let Some(mode) = object.get("mode")
        && !mode.is_null()
    {
        return if mode.as_str() == Some("fixed") {
            object.get("value").cloned().filter(|value| !value.is_null())
        } else {
            None
        };
    }

    Some(current).filter(|value| !value.is_null())
}

fn php_index(value: &Value, segment: &str) -> Option<Value> {
    match value {
        Value::Object(object) => object.get(segment).cloned(),
        Value::Array(items) => segment
            .parse::<usize>()
            .ok()
            .and_then(|index| items.get(index))
            .cloned(),
        _ => None,
    }
}

fn has_value(value: Option<&Value>) -> bool {
    let mut value = value.cloned().unwrap_or(Value::Null);
    if let Value::Object(object) = &value
        && object.get("mode").is_some_and(|mode| !mode.is_null())
    {
        if object.get("mode").and_then(Value::as_str) == Some("object") {
            let has_fields = object
                .get("fields")
                .is_some_and(|fields| !matches!(fields, Value::Array(items) if items.is_empty()));
            return has_fields
                || object
                    .get("value")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.trim().is_empty());
        }
        value = object.get("value").cloned().unwrap_or(Value::Null);
    }

    match value {
        Value::String(value) => !value.trim().is_empty(),
        Value::Null => false,
        _ => true,
    }
}

fn validate_capability(node_name: &str, input: &str, resource_id: &str, resources: &[Value]) -> laravel::Result<()> {
    let Some(resource) = resources
        .iter()
        .find(|candidate| candidate.get("id").and_then(Value::as_str) == Some(resource_id))
    else {
        return Ok(());
    };

    if node_name == "$mcpClientTool" && resource.get("type").and_then(Value::as_str) != Some("mcp_credentials") {
        return Err(invalid(format!("{node_name} requires an MCP Credentials variable.")));
    }
    if node_name == "$totp" && resource.get("is_totp") != Some(&Value::Bool(true)) {
        return Err(invalid(format!("{node_name} requires a TOTP variable.")));
    }

    let required = match (input, node_name) {
        ("ai-vision-model", _) => "vision",
        ("ai-model", _) => "text",
        (_, "$dataTableDelete") => "delete_table",
        (_, "$dataTableUpdate") => "alter_schema",
        (_, "$dataTableInsertRow" | "$dataTableUpdateRows" | "$dataTableUpsertRows" | "$dataTableDeleteRows") => {
            "write_rows"
        }
        _ => return Ok(()),
    };
    let granted = resource
        .get("capabilities")
        .and_then(|capabilities| capabilities.get(required))
        == Some(&Value::Bool(true));
    if !granted {
        return Err(invalid(format!(
            "{node_name} requires a resource with the {required} capability."
        )));
    }

    Ok(())
}

fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(value) => !value.is_empty() && value != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(_) => true,
    }
}

fn invalid(message: String) -> laravel::Error {
    InvalidInput::new().with("nodal_graph", message).into()
}
