pub mod data_table_columns;
pub mod data_table_rows;
pub mod data_tables;
pub mod flow_search;
pub mod flow_versions;
pub mod flows;
mod input;
pub mod media_assets;
pub mod media_folders;
pub mod runs;
pub mod teams;
pub mod users;
pub mod workspace_members;
pub mod workspaces;

use std::collections::HashMap;

use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::models::{DataTable, DataTableColumn, Flow, User, Workspace};
use crate::policies::Ability;
use crate::proprietary::authorization::visibility;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{FlowPolicy, ScopedResource, WorkspacePolicy, scoped};
use crate::support::json as php_json;

/// `{"error": message}` with a status, the API's own error responses.
fn error(status: u16, message: &str) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(json!({ "error": message })),
    )
        .into_response()
}

fn json_status(status: StatusCode, body: impl Into<Value>) -> Response {
    (status, Json(body.into())).into_response()
}

/// `toIso8601String()`: `2026-10-05T19:30:00+00:00`.
fn iso8601(timestamp: Option<&Timestamp>) -> Value {
    timestamp.map_or(Value::Null, |timestamp| {
        Value::String(timestamp.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string())
    })
}

/// `toJSON()`: `2026-10-05T19:30:00.000000Z`.
fn to_json(timestamp: Option<&Timestamp>) -> Value {
    timestamp.map_or(Value::Null, |timestamp| Value::String(php_json::format(timestamp)))
}

/// The 404 that route model binding answers for an unknown key.
fn model_not_found(model: &str, key: &str) -> laravel::Error {
    laravel::abort_with(404, format!("No query results for model [App\\Models\\{model}] {key}"))
}

async fn bound_workspace(id: &str) -> laravel::Result<Workspace> {
    Workspace::find(id.to_owned())
        .await?
        .ok_or_else(|| model_not_found("Workspace", id))
}

async fn bound_user(id: &str) -> laravel::Result<User> {
    User::find(id.to_owned())
        .await?
        .ok_or_else(|| model_not_found("User", id))
}

/// A workspace by id or lookup key that the user may view.
async fn api_workspace(identifier: &str, user: &User) -> laravel::Result<Workspace> {
    let workspace = Workspace::query()
        .filter(Workspace::id.eq(identifier) | Workspace::lookup_key.eq(identifier))
        .first()
        .await?;
    match workspace {
        Some(workspace) if user.can(WorkspacePolicy::view, &workspace).await? => Ok(workspace),
        _ => Err(laravel::abort_with(404, "Workspace not found.")),
    }
}

/// A workspace resource: 404 when the user can't view it, 403 when the ability is denied.
async fn api_resource<R: ScopedResource>(
    resource: Option<R>,
    user: &User,
    ability: Ability,
    label: &str,
) -> laravel::Result<R> {
    let resource = match resource {
        Some(resource) if scoped::allows(user, Ability::View, &resource).await? => resource,
        _ => return Err(laravel::abort_with(404, format!("{label} not found."))),
    };
    if ability != Ability::View && !scoped::allows(user, ability, &resource).await? {
        return Err(laravel::abort_with(403, "Forbidden."));
    }

    Ok(resource)
}

async fn api_data_table(identifier: &str, user: &User, ability: Ability) -> laravel::Result<DataTable> {
    api_resource(
        DataTable::find(identifier.to_owned()).await?,
        user,
        ability,
        "Data table",
    )
    .await
}

async fn api_data_table_column(table: &DataTable, identifier: &str) -> laravel::Result<DataTableColumn> {
    DataTableColumn::query()
        .filter(DataTableColumn::data_table_id.eq(&table.id))
        .filter(DataTableColumn::id.eq(identifier))
        .first()
        .await?
        .ok_or_else(|| laravel::abort_with(404, "Data table column not found."))
}

fn api_row_id(identifier: &str) -> laravel::Result<i64> {
    let id = identifier
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| identifier.parse::<i64>().ok())
        .flatten()
        .filter(|id| *id >= 1);

    id.ok_or_else(|| laravel::abort_with(404, "Data table row not found."))
}

/// Rejects a folder target sent together with an explicit placement.
fn reject_combined_placement(input: &Map<String, Value>, folder_key: &str) -> laravel::Result<()> {
    let has_placement = ["visibility", "team_id", "user_id"]
        .iter()
        .any(|key| input.contains_key(*key));
    if input.contains_key(folder_key) && has_placement {
        return Err(input::invalid(
            folder_key,
            "A folder target cannot be combined with visibility, team_id or user_id.",
        ));
    }

    Ok(())
}

/// A flow the user may see, by id.
async fn resolve_flow(id: &str, user: &User) -> laravel::Result<Option<Flow>> {
    Flow::query()
        .filter(visibility::flows_for_user(user, None).await?)
        .filter(Flow::id.eq(id))
        .first()
        .await
}

async fn can_access_flow(user: &User, flow: &Flow) -> laravel::Result<bool> {
    user.can(FlowPolicy::view, flow).await
}

/// The visible flow, or the API's 404 / 403 response.
async fn authorized_flow(id: &str, user: &User) -> laravel::Result<Result<Flow, Response>> {
    let Some(flow) = resolve_flow(id, user).await? else {
        return Ok(Err(error(404, "Flow not found.")));
    };
    if !can_access_flow(user, &flow).await? {
        return Ok(Err(error(403, "Forbidden.")));
    }

    Ok(Ok(flow))
}

/// User names by id, as the `user:id,name` eager load reads them.
async fn user_names<'a>(ids: impl IntoIterator<Item = &'a str>) -> laravel::Result<HashMap<String, String>> {
    let mut ids: Vec<&str> = ids.into_iter().collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let users = User::query().filter(User::id.is_in(ids)).get().await?;

    Ok(users.into_iter().map(|user| (user.id, user.name)).collect())
}

/// Team names by id, as the `team:id,name` eager load reads them.
async fn team_names<'a>(ids: impl IntoIterator<Item = &'a str>) -> laravel::Result<HashMap<String, String>> {
    let mut ids: Vec<&str> = ids.into_iter().collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let teams = WorkspaceTeam::query()
        .filter(WorkspaceTeam::id.is_in(ids))
        .get()
        .await?;

    Ok(teams.into_iter().map(|team| (team.id, team.name)).collect())
}
