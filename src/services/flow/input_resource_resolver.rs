use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\$\{(?:channels|mailboxWatchers|aiModels|dataTables|mediaAssets)\.([a-zA-Z0-9_.-]+)\}$")
        .expect("valid resource reference pattern")
});

/// Replaces `${dataTables.dt_x}`-style resource references in run input with the bare IDs.
pub fn resolve(input: &Value) -> Value {
    match input {
        Value::String(value) => match REFERENCE.captures(value) {
            Some(captures) => Value::String(captures[1].to_owned()),
            None => input.clone(),
        },
        Value::Array(items) => Value::Array(items.iter().map(resolve).collect()),
        Value::Object(items) => Value::Object(items.iter().map(|(key, value)| (key.clone(), resolve(value))).collect()),
        _ => input.clone(),
    }
}
