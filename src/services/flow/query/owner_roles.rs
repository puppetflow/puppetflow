use std::collections::HashMap;

use serde_json::{Value, json};

use crate::services::explorer::ownership::{owner_workspace_roles, role_of};
use crate::services::flow::serialization::insert_flow_attribute;

/// Sets `owner_workspace_role` on every item of the projected trees (in `items`, `rootItems`,
/// `children` and `tree`) and of the projected flow lists.
pub async fn project_trees(
    workspace_id: &str,
    trees: &mut [Value],
    lists: &mut [&mut Vec<Value>],
) -> laravel::Result<()> {
    let mut owner_ids = Vec::new();
    collect_owner_ids(trees, &mut owner_ids);
    for list in lists.iter() {
        owner_ids.extend(list.iter().filter_map(owner_id));
    }
    let roles = owner_workspace_roles(workspace_id, owner_ids).await?;

    inject(trees, &roles);
    for list in lists.iter_mut() {
        for item in list.iter_mut() {
            set_model_role(item, &roles);
        }
    }

    Ok(())
}

/// Sets `owner_workspace_role` on projected models from their `owner_key` column.
pub async fn project_models(workspace_id: &str, items: &mut [Value], owner_key: &str) -> laravel::Result<()> {
    let owner_ids: Vec<String> = items
        .iter()
        .filter_map(|item| item.get(owner_key).and_then(Value::as_str).map(str::to_owned))
        .collect();
    if owner_ids.is_empty() {
        return Ok(());
    }
    let roles = owner_workspace_roles(workspace_id, owner_ids).await?;
    for item in items {
        let role = role_of(&roles, item.get(owner_key).and_then(Value::as_str));
        if let Some(item) = item.as_object_mut() {
            let index = item
                .keys()
                .position(|key| APPENDED_OR_RELATIONS.contains(&key.as_str()))
                .unwrap_or(item.len());
            item.shift_insert(index, "owner_workspace_role".to_owned(), json!(role));
        }
    }

    Ok(())
}

/// The keys a child model serializes after its attributes.
const APPENDED_OR_RELATIONS: [&str; 5] = ["endpoint_url", "user", "team", "mailbox", "flow"];

fn owner_id(item: &Value) -> Option<String> {
    item.get("owner_id").and_then(Value::as_str).map(str::to_owned)
}

fn set_role(item: &mut Value, roles: &HashMap<String, String>) {
    let role = role_of(roles, item.get("owner_id").and_then(Value::as_str));
    if let Some(item) = item.as_object_mut() {
        item.insert("owner_workspace_role".to_owned(), json!(role));
    }
}

fn set_model_role(item: &mut Value, roles: &HashMap<String, String>) {
    let role = role_of(roles, item.get("owner_id").and_then(Value::as_str));
    if let Some(item) = item.as_object_mut() {
        insert_flow_attribute(item, "owner_workspace_role", json!(role));
    }
}

fn collect_owner_ids(nodes: &[Value], owner_ids: &mut Vec<String>) {
    for node in nodes {
        for key in ["items", "rootItems"] {
            if let Some(items) = node.get(key).and_then(Value::as_array) {
                owner_ids.extend(items.iter().filter_map(owner_id));
            }
        }
        for key in ["children", "tree"] {
            if let Some(children) = node.get(key).and_then(Value::as_array) {
                collect_owner_ids(children, owner_ids);
            }
        }
    }
}

fn inject(nodes: &mut [Value], roles: &HashMap<String, String>) {
    for node in nodes {
        let Some(node) = node.as_object_mut() else {
            continue;
        };
        for key in ["items", "rootItems"] {
            if let Some(Value::Array(items)) = node.get_mut(key) {
                items
                    .iter_mut()
                    .filter(|item| item.is_object())
                    .for_each(|item| set_role(item, roles));
            }
        }
        for key in ["children", "tree"] {
            if let Some(Value::Array(children)) = node.get_mut(key) {
                inject(children, roles);
            }
        }
    }
}
