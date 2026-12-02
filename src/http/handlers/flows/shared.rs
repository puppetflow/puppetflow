use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::{InvalidInput, Rule, Rules};
use serde_json::{Map, Value};

use crate::models::{Flow, Folder};
use crate::proprietary::services::feature_flags;
use crate::services::flow::persistence;

/// Restricts `field` to the visibility scopes this instance allows.
pub async fn scope_rule(rules: Rules, field: &str) -> laravel::Result<Rules> {
    Ok(rules.field(field, [Rule::one_of(feature_flags::allowed_scopes("owner").await?)]))
}

pub fn ensure_in_workspace(flow: &Flow, workspace_id: &str) -> laravel::Result<()> {
    laravel::abort_if(flow.workspace_id != workspace_id, 404)
}

/// The folder with this ID in the workspace, failing validation on `key` when there is none.
pub async fn resolve_workspace_folder_id(
    id: Option<&str>,
    workspace_id: &str,
    key: &str,
) -> laravel::Result<Option<String>> {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };

    let folder_id = Folder::query()
        .filter(Folder::workspace_id.eq(workspace_id))
        .filter(Folder::id.eq(id))
        .value(Folder::id)
        .await?;

    match folder_id {
        Some(folder_id) => Ok(Some(folder_id)),
        None => Err(InvalidInput::new().with(key, "The selected folder is invalid.").into()),
    }
}

/// The request's input restricted to `keys`, keeping the fields it sent as `null`.
pub fn submitted(request: &Request, keys: &[&str]) -> laravel::Result<Map<String, Value>> {
    let input: Map<String, Value> = request.parse()?;

    Ok(input
        .into_iter()
        .filter(|(key, _)| keys.contains(&key.as_str()))
        .collect())
}

/// `default_inputs` as the JSON body sent it: blank text inputs stay `""` instead of `null`.
pub fn raw_default_inputs(request: &Request) -> Option<Value> {
    let is_json = request
        .header("content-type")
        .is_some_and(|content_type| content_type.contains("/json") || content_type.contains("+json"));
    if !is_json {
        return None;
    }

    let mut body: Map<String, Value> = serde_json::from_slice(request.content()?).ok()?;

    body.remove("default_inputs")
}

/// Refuses to overwrite a draft that changed after `client_updated_at`, the time the client read it.
pub fn ensure_current(client_updated_at: Option<&str>, flow: &Flow, message: &str) -> laravel::Result<()> {
    let Some(client) = client_updated_at
        .filter(|value| !value.is_empty())
        .and_then(|value| persistence::timestamp(&Value::String(value.to_owned())))
    else {
        return Ok(());
    };

    let server: Option<Timestamp> = flow.content_updated_at.or(flow.updated_at);
    match server {
        Some(server) if server > client => Err(InvalidInput::new().with("client_updated_at", message).into()),
        _ => Ok(()),
    }
}

pub fn editor_url(flow: &Flow) -> String {
    format!("{}#code", laravel::url::to(&format!("/flows/{}", flow.id)))
}
