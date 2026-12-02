use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::models::{Flow, FlowVersion, Folder};
use crate::services::storage::uploads;
use crate::support::json::format as php_date;

const FLOW_RELATIONS: [&str; 7] = [
    "workspace",
    "workspace_proxy",
    "folder",
    "workspace_folder",
    "team",
    "owner",
    "published_version",
];

/// A flow as the frontend has always received it: its columns, `icon_url` and `library_locked`.
pub fn flow(flow: &Flow) -> Map<String, Value> {
    let mut attributes = columns(flow, &FLOW_RELATIONS);
    for (key, value) in [
        ("last_run_at", &flow.last_run_at),
        ("created_at", &flow.created_at),
        ("updated_at", &flow.updated_at),
        ("library_imported_at", &flow.library_imported_at),
        ("content_updated_at", &flow.content_updated_at),
    ] {
        attributes.insert(key.to_owned(), date(value.as_ref()));
    }
    attributes.insert("icon_url".to_owned(), json!(icon_url(flow)));
    attributes.insert("library_locked".to_owned(), json!(is_library_locked(flow)));

    attributes
}

/// Adds an attribute the way Eloquent's `setAttribute` and `withCount` do: after the columns, before
/// the appended `icon_url` and `library_locked` and the relations.
pub fn insert_flow_attribute(attributes: &mut Map<String, Value>, key: &str, value: Value) {
    match attributes.keys().position(|existing| existing == "icon_url") {
        Some(index) => {
            attributes.shift_insert(index, key.to_owned(), value);
        }
        None => {
            attributes.insert(key.to_owned(), value);
        }
    }
}

pub fn flow_value(flow: &Flow) -> Value {
    Value::Object(self::flow(flow))
}

/// A flow loaded with only `columns`, with its appended attributes. Like PHP, the icon URL's cache
/// buster is `0` when `updated_at` wasn't loaded.
pub fn flow_columns(flow: &Flow, columns: &[&str]) -> Map<String, Value> {
    let mut all = self::flow(flow);
    let mut attributes: Map<String, Value> = columns
        .iter()
        .map(|column| ((*column).to_owned(), all.remove(*column).unwrap_or(Value::Null)))
        .collect();
    let icon_url = if columns.contains(&"updated_at") {
        icon_url(flow)
    } else {
        icon_url_versioned(flow, 0)
    };
    attributes.insert("icon_url".to_owned(), json!(icon_url));
    attributes.insert("library_locked".to_owned(), json!(is_library_locked(flow)));

    attributes
}

pub fn folder_value(folder: &Folder) -> Value {
    Value::Object(self::folder(folder))
}

pub fn folder(folder: &Folder) -> Map<String, Value> {
    let mut attributes = columns(folder, &["team", "workspace", "owner", "parent"]);
    attributes.insert("created_at".to_owned(), date(folder.created_at.as_ref()));
    attributes.insert("updated_at".to_owned(), date(folder.updated_at.as_ref()));

    attributes
}

pub fn flow_version(version: &FlowVersion) -> Map<String, Value> {
    let mut attributes = columns(version, &["flow", "publisher"]);
    attributes.insert("published_at".to_owned(), json!(php_date(&version.published_at)));
    attributes.insert("created_at".to_owned(), date(version.created_at.as_ref()));
    attributes.insert("updated_at".to_owned(), date(version.updated_at.as_ref()));

    attributes
}

pub fn icon_url(flow: &Flow) -> Option<String> {
    let version = flow
        .updated_at
        .map(|updated_at| updated_at.as_second())
        .unwrap_or_default();

    icon_url_versioned(flow, version)
}

pub fn icon_url_versioned(flow: &Flow, version: i64) -> Option<String> {
    let path = flow.icon_upload_path.as_deref().filter(|path| !path.is_empty())?;
    if flow.icon_type != "upload" {
        return None;
    }

    uploads::url(path, Some(version)).ok()
}

pub fn is_library_locked(flow: &Flow) -> bool {
    flow.library_reference
        .as_deref()
        .is_some_and(|reference| !reference.is_empty() && reference != "0")
}

pub fn date(value: Option<&laravel::time::Timestamp>) -> Value {
    value.map_or(Value::Null, |value| Value::String(php_date(value)))
}

/// A model's serialized columns without its `relations`, its `dates` in the PHP format.
pub fn model(model: &impl Serialize, relations: &[&str], dates: &[&str]) -> Map<String, Value> {
    let mut attributes = columns(model, relations);
    for key in dates {
        let formatted = attributes
            .get(*key)
            .and_then(Value::as_str)
            .and_then(|value| value.parse::<laravel::time::Timestamp>().ok())
            .map(|value| php_date(&value));
        if let Some(formatted) = formatted {
            attributes.insert((*key).to_owned(), Value::String(formatted));
        }
    }

    attributes
}

/// `{id, name}` of a relation loaded with only these columns.
pub fn id_name(id: &str, name: &str) -> Value {
    json!({ "id": id, "name": name })
}

fn columns(model: &impl Serialize, relations: &[&str]) -> Map<String, Value> {
    let mut attributes = match serde_json::to_value(model) {
        Ok(Value::Object(attributes)) => attributes,
        _ => Map::new(),
    };
    for relation in relations {
        attributes.remove(*relation);
    }

    attributes
}
