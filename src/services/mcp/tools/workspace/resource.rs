//! Helpers shared by the tools that read and update workspace resources.

use laravel::db::{Condition, col};
use laravel::time::Timestamp;
use serde_json::{Map, Value};

use crate::services::mcp::tools::{McpArguments, arguments};
use crate::support::coerce;

pub fn iso8601(value: Option<&Timestamp>) -> Value {
    value.map_or(Value::Null, |value| {
        Value::String(value.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string())
    })
}

pub fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// The text argument trimmed, or an empty string.
pub fn trimmed(arguments: &McpArguments, key: &str) -> String {
    coerce::trim(&arguments::string(arguments, key, "")).to_owned()
}

/// The group filter of a search: a sent `group` keeps that exact group, and a null or blank one
/// keeps the ungrouped resources.
pub fn group_filter(arguments: &McpArguments, column: &str) -> Option<Condition> {
    let group = arguments.get("group")?;
    match group.as_str().map(coerce::trim) {
        Some(group) if !group.is_empty() => Some(col(column).eq(group.to_owned())),
        _ => Some(col(column).is_null()),
    }
}

/// `true` only for a JSON `true`, as a strict comparison of the raw argument.
pub fn is_true(arguments: &McpArguments, key: &str) -> bool {
    arguments.get(key) == Some(&Value::Bool(true))
}

/// The sent text of a nullable update such as a group: trimmed, with falsy text (`""` or `"0"`)
/// stored as null.
pub fn trimmed_or_null(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(coerce::trim)
        .filter(|group| !group.is_empty() && *group != "0")
        .map(str::to_owned)
}
