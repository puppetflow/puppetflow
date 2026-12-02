use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Number, Value};

use crate::dto::library::{BLUEPRINT_INPUT_TYPES, LibraryFlowItem, LibraryInputDefinition};
use crate::models::Flow;
use crate::support::coerce;

pub const TYPES: [&str; 11] = BLUEPRINT_INPUT_TYPES;

const REFERENCE_TYPES: [&str; 5] = ["channel", "mailbox-watcher", "ai-model", "datatable", "media"];

static LINE_BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r\n|[\n\x0B\x0C\r]").expect("valid regex"));

static INPUT_TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^//(?-u:\s)*@(?i:input)(?-u:\s)+([a-zA-Z_$][a-zA-Z0-9_$]*)(?-u:\s)+\[([a-zA-Z-]+)\](?:(?-u:\s)*:(?-u:\s)*(.*))?$",
    )
    .expect("valid regex")
});

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InputSchemaDiff {
    pub added: Vec<InputChange>,
    pub removed: Vec<InputChange>,
    pub type_changed: Vec<InputTypeChange>,
    pub has_changes: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InputChange {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InputTypeChange {
    pub name: String,
    pub before: String,
    pub after: String,
}

pub fn default_value_for_type(kind: &str) -> Value {
    if is_string_backed_type(kind) {
        Value::String(String::new())
    } else {
        Value::Null
    }
}

pub fn current_definitions(flow: &Flow, latest: Option<&LibraryFlowItem>) -> Vec<LibraryInputDefinition> {
    if let Some(definitions) = flow
        .blueprint_input_definitions
        .as_ref()
        .filter(|value| coerce::is_array(value))
    {
        return normalize(definitions);
    }

    if flow.flow_type == "code" {
        return from_code(flow.code.as_deref().unwrap_or_default());
    }

    if let Some(latest) = latest
        && let Some(sha) = flow
            .library_source_sha
            .as_deref()
            .filter(|sha| !sha.is_empty() && *sha != "0")
        && sha == latest.item.source_sha
    {
        return latest.input_definitions.clone();
    }

    Vec::new()
}

/// Carries current values over when an input keeps its name and type, and defaults the rest.
pub fn reconcile(
    old_definitions: &[LibraryInputDefinition],
    new_definitions: &[LibraryInputDefinition],
    current_values: &Value,
) -> Map<String, Value> {
    new_definitions
        .iter()
        .map(|definition| {
            let old = old_definitions.iter().rev().find(|old| old.name == definition.name);
            let current = coerce::array_get(current_values, &definition.name);
            let value = match (old, current) {
                (Some(old), Some(current)) if old.kind == definition.kind => current.clone(),
                _ => definition.default.clone(),
            };

            (definition.name.clone(), value)
        })
        .collect()
}

/// Keeps only values matching the schema, filling missing ones with defaults.
pub fn sanitize(definitions: &[LibraryInputDefinition], values: &Value) -> Map<String, Value> {
    reconcile(definitions, definitions, values)
}

pub fn diff(old_definitions: &[LibraryInputDefinition], new_definitions: &[LibraryInputDefinition]) -> InputSchemaDiff {
    let old_by_name = by_name(old_definitions);
    let new_by_name = by_name(new_definitions);
    let mut added = Vec::new();
    let mut type_changed = Vec::new();

    for (name, definition) in &new_by_name {
        match old_by_name.iter().find(|(old_name, _)| old_name == name) {
            None => added.push(InputChange {
                name: name.clone(),
                kind: definition.kind.clone(),
            }),
            Some((_, old)) if old.kind != definition.kind => type_changed.push(InputTypeChange {
                name: name.clone(),
                before: old.kind.clone(),
                after: definition.kind.clone(),
            }),
            Some(_) => {}
        }
    }
    let removed: Vec<InputChange> = old_by_name
        .iter()
        .filter(|(name, _)| !new_by_name.iter().any(|(new_name, _)| new_name == name))
        .map(|(name, definition)| InputChange {
            name: name.clone(),
            kind: definition.kind.clone(),
        })
        .collect();

    InputSchemaDiff {
        has_changes: !added.is_empty() || !removed.is_empty() || !type_changed.is_empty(),
        added,
        removed,
        type_changed,
    }
}

/// Reads the `// @input name [type]: default` lines heading a flow's code.
pub fn from_code(code: &str) -> Vec<LibraryInputDefinition> {
    let mut definitions = Vec::new();
    for line in LINE_BREAK.split(code) {
        let line = coerce::trim(line);
        if line.is_empty() {
            continue;
        }
        if !line.starts_with("//") {
            break;
        }
        let Some(captures) = INPUT_TAG.captures(line) else {
            continue;
        };

        let kind = captures[2].to_ascii_lowercase();
        let source = captures.get(3).map_or("", |source| source.as_str());
        if let Some(default) = parse_default(&kind, source) {
            definitions.push(LibraryInputDefinition {
                name: captures[1].to_owned(),
                kind,
                default,
            });
        }
    }

    definitions
}

pub(crate) fn normalize(definitions: &Value) -> Vec<LibraryInputDefinition> {
    coerce::array_values(definitions)
        .unwrap_or_default()
        .into_iter()
        .filter(|definition| coerce::is_array(definition))
        .filter_map(|definition| {
            let name = coerce::get_str(definition, "name")?;
            let kind = coerce::get_str(definition, "type").filter(|kind| TYPES.contains(kind))?;
            let default = coerce::array_get(definition, "default")?;

            Some(LibraryInputDefinition {
                name: name.to_owned(),
                kind: kind.to_owned(),
                default: default.clone(),
            })
        })
        .collect()
}

fn by_name(definitions: &[LibraryInputDefinition]) -> Vec<(String, &LibraryInputDefinition)> {
    let mut by_name: Vec<(String, &LibraryInputDefinition)> = Vec::new();
    for definition in definitions {
        match by_name.iter_mut().find(|(name, _)| *name == definition.name) {
            Some(entry) => entry.1 = definition,
            None => by_name.push((definition.name.clone(), definition)),
        }
    }

    by_name
}

fn parse_default(kind: &str, source: &str) -> Option<Value> {
    if !TYPES.contains(&kind) {
        return None;
    }

    let source = coerce::trim(source);
    if source.is_empty() {
        return Some(default_value_for_type(kind));
    }
    if is_string_backed_type(kind) {
        return Some(match serde_json::from_str::<Value>(source) {
            Ok(Value::String(decoded)) => Value::String(decoded),
            _ => Value::String(source.to_owned()),
        });
    }

    let text = Value::String(source.to_owned());
    match kind {
        "number" if coerce::is_numeric(&text) => {
            if source.contains('.') {
                source.parse::<f64>().ok().and_then(Number::from_f64).map(Value::Number)
            } else {
                coerce::to_int(&text).map(Value::from)
            }
        }
        "boolean" if source == "true" || source == "false" => Some(Value::Bool(source == "true")),
        "null" if source == "null" => Some(Value::Null),
        "array" => serde_json::from_str::<Value>(source).ok().filter(Value::is_array),
        "object" => serde_json::from_str::<Value>(source).ok().filter(Value::is_object),
        _ => None,
    }
}

fn is_string_backed_type(kind: &str) -> bool {
    kind == "string" || REFERENCE_TYPES.contains(&kind)
}
