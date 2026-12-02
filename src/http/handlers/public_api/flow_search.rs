// Explicit proprietary scope: the paid team/workspace visibility and replay fields in this file
// implement paid Puppetflow features and are licensed under the Puppetflow Proprietary License.
// See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::authorized_flow;
use super::input;
use crate::models::{Flow, FlowRun, Folder, User, Workspace};
use crate::proprietary::authorization::visibility;
use crate::services::flow::serialization as flow_serialization;
use crate::services::library::input_schemas;
use crate::services::runs::search::{self, SEARCH_COLUMNS};
use crate::services::runs::serialization::{self, Projection};

/// The flow columns that run searches load with each run.
const RUN_FLOW_COLUMNS: &[&str] = &[
    "id",
    "name",
    "icon_type",
    "icon_value",
    "icon_color",
    "icon_upload_path",
    "timeout_seconds",
    "flow_type",
    "nodal_graph",
    "finally_enabled",
    "keyboard_speed",
    "viewport_width",
    "viewport_height",
    "owner_id",
    "workspace_id",
    "team_id",
];

const FLOW_RUN_COLUMNS: &[&str] = &[
    "id",
    "flow_id",
    "trigger_id",
    "status",
    "duration_ms",
    "legend",
    "resolved_secrets",
    "created_at",
];

#[derive(serde::Deserialize)]
pub struct FlowParams {
    id: String,
}

pub async fn flows(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = input::all(&request);
    let mut query = Flow::query().filter(visibility::flows_for_user(&user, None).await?);

    if let Some(search) = truthy_string(&input, "search") {
        let pattern = format!("%{search}%");
        query = query.filter(
            Flow::name.like(pattern.as_str())
                | Flow::description.like(pattern.as_str())
                | Flow::id.like(pattern.as_str()),
        );
    }
    if let Some(name) = truthy_string(&input, "name") {
        query = query.filter(Flow::name.like(format!("%{name}%").as_str()));
    }
    let flow_type_key = if input.contains_key("flow_type") {
        "flow_type"
    } else {
        "type"
    };
    if let Some(flow_type) = truthy_string(&input, flow_type_key) {
        query = query.filter(Flow::flow_type.eq(flow_type));
    }

    let folder_id = input::string(&input, "folder_id").unwrap_or_default().trim().to_owned();
    if !folder_id.is_empty() {
        let folder = Folder::query()
            .filter(visibility::folders_for_user(&user, None).await?)
            .filter(Folder::id.eq(&folder_id))
            .first()
            .await?
            .ok_or_else(|| laravel::abort(404))?;
        query = query.filter(Flow::folder_id.eq(&folder.id) | Flow::workspace_folder_id.eq(&folder.id));
    }

    let limit = input::integer_or(&input, "limit", 50).clamp(1, 100) as u64;
    let flows = query.order_by(Flow::name.asc()).limit(limit).get().await?;

    Ok(Json(Value::Array(
        flows
            .iter()
            .map(|flow| {
                let attributes = flow_serialization::flow(flow);
                let field = |key: &str| attributes.get(key).cloned().unwrap_or(Value::Null);
                json!({
                    "id": flow.id,
                    "name": flow.name,
                    "description": field("description"),
                    "flow_type": flow.flow_type,
                    "folder_id": flow.folder_id,
                    "workspace_folder_id": flow.workspace_folder_id,
                    "is_published": flow.is_published,
                    "queue_index": flow.queue_index,
                    "default_inputs": field("default_inputs"),
                    "updated_at": field("updated_at"),
                })
            })
            .collect(),
    )))
}

pub async fn search_runs(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let input = input::all(&request);
    let requested_workspace_id = input::string(&input, "workspace_id")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let workspace_id = if requested_workspace_id.is_empty() {
        None
    } else {
        let workspace = Workspace::find(requested_workspace_id)
            .await?
            .ok_or_else(|| laravel::abort(404))?;
        Some(workspace.id)
    };
    let mut query = search::visible_runs(&user, workspace_id.as_deref()).await?;

    let flow_id = input::string(&input, "flow_id").unwrap_or_default().trim().to_owned();
    if !flow_id.is_empty() {
        let flow = match authorized_flow(&flow_id, &user).await? {
            Ok(flow) => flow,
            Err(response) => return Ok(response),
        };
        query = query.filter(FlowRun::flow_id.eq(&flow.id));
    }

    for condition in search::filter_conditions(&Value::Object(input::query(&request))).await? {
        query = query.filter(condition);
    }

    let mut columns: Vec<&str> = SEARCH_COLUMNS.to_vec();
    let mut visible: Vec<&str> = Vec::new();
    if input::boolean(&input, "logs") {
        columns.push("console_logs");
        visible.push("console_logs");
    }
    if input::boolean(&input, "code") {
        columns.push("code_snapshot");
        visible.push("code_snapshot");
    }

    let per_page = input::integer_or(&input, "per_page", 50).clamp(1, 100) as u64;
    let page = query.paginate(per_page).await?;
    let flows = run_flows(page.items()).await?;
    let serialized = serialization::client_runs(page.items(), Projection::list(&columns).visible(&visible)).await?;
    let mut serialized = serialized.into_iter();
    let page = page.map(|run| {
        let mut array = match serialized.next() {
            Some(Value::Object(array)) => array,
            _ => Map::new(),
        };
        let trigger = array.remove("trigger").unwrap_or(Value::Null);
        array.insert(
            "flow".to_owned(),
            flows.get(&run.flow_id).cloned().unwrap_or(Value::Null),
        );
        array.insert("trigger".to_owned(), trigger);
        Value::Object(array)
    });

    Ok(Json(serde_json::to_value(page)?).into_response())
}

pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FlowParams>,
) -> laravel::Result<Response> {
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    let attributes = flow_serialization::flow(&flow);
    let field = |key: &str| attributes.get(key).cloned().unwrap_or(Value::Null);

    let mut data = Map::new();
    for key in [
        "id",
        "name",
        "description",
        "readme",
        "code",
        "source_type",
        "flow_type",
        "nodal_graph",
    ] {
        data.insert(key.to_owned(), field(key));
    }
    data.insert("folder_id".to_owned(), json!(flow.folder_id));
    data.insert("workspace_folder_id".to_owned(), json!(flow.workspace_folder_id));
    data.insert("workspace_id".to_owned(), json!(flow.workspace_id));
    data.insert("team_id".to_owned(), json!(flow.team_id));
    data.insert("owner_id".to_owned(), json!(flow.owner_id));
    for key in [
        "is_published",
        "queue_index",
        "visibility",
        "manual_input",
        "default_inputs",
    ] {
        data.insert(key.to_owned(), field(key));
    }
    data.insert(
        "input_definitions".to_owned(),
        serde_json::to_value(input_schemas::current_definitions(&flow, None))?,
    );
    for key in [
        "timeout_seconds",
        "operator_seconds",
        "max_retries",
        "include_raw_output",
        "include_input_in_output",
        "include_context_in_output",
        "always_success_response",
        "export_artifacts_screenshots",
        "export_artifacts_downloads",
        "export_artifacts_recording",
        "runs_retention_limit",
        "viewport_width",
        "viewport_height",
        "keyboard_speed",
        "user_agent",
        "language",
        "disable_web_security",
        "click_markers_enabled",
        "finally_enabled",
        "library_locked",
        "library_namespace",
        "library_reference",
        "library_source_path",
        "library_source_sha",
        "library_source_url",
        "library_imported_at",
        "last_run_at",
        "icon_type",
        "icon_value",
        "icon_color",
        "cover_color",
        "icon_url",
        "created_at",
        "updated_at",
    ] {
        data.insert(key.to_owned(), field(key));
    }

    Ok(Json(Value::Object(data)).into_response())
}

pub async fn runs(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FlowParams>,
    request: Request,
) -> laravel::Result<Response> {
    let flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    let input = input::all(&request);
    let mut query = search::visible_runs(&user, Some(&flow.workspace_id))
        .await?
        .filter(FlowRun::flow_id.eq(&flow.id));

    if let Some(search) = truthy_string(&input, "search") {
        let pattern = format!("%{search}%");
        let driver = db::default_connection()?.driver();
        query = query.filter(
            search::like(driver, col("flow_runs.id"), pattern.clone()) | FlowRun::status.like(pattern.as_str()),
        );
    }
    if let Some(status) = truthy_string(&input, "status") {
        query = query.filter(FlowRun::status.eq(status));
    }

    let runs = query.limit(50).get().await?;
    let flows = run_flows(&runs).await?;
    let projection = Projection::list(FLOW_RUN_COLUMNS).without_relations();
    let serialized: Vec<Value> = runs
        .iter()
        .map(|run| {
            let mut array = serialization::client_array(run, projection);
            array.insert("triggered_by_user".to_owned(), Value::Null);
            array.insert(
                "flow".to_owned(),
                flows.get(&run.flow_id).cloned().unwrap_or(Value::Null),
            );
            array.insert(
                "trigger".to_owned(),
                run.trigger_id
                    .as_ref()
                    .map_or(Value::Null, |trigger_id| json!({ "id": trigger_id })),
            );
            Value::Object(array)
        })
        .collect();

    Ok(Json(Value::Array(serialized)).into_response())
}

pub async fn folders(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Json<Value>> {
    let input = input::all(&request);
    let mut query = Folder::query().filter(visibility::folders_for_user(&user, None).await?);
    if let Some(search) = truthy_string(&input, "search") {
        query = query.filter(Folder::name.like(format!("%{search}%").as_str()));
    }
    let folders = query.order_by(Folder::name.asc()).get().await?;

    Ok(Json(Value::Array(
        folders
            .iter()
            .map(|folder| {
                json!({
                    "id": folder.id,
                    "name": folder.name,
                    "parent_id": folder.parent_id,
                    "is_shared": folder.is_shared,
                })
            })
            .collect(),
    )))
}

/// `$request->string($key)` when PHP reads it as truthy: neither empty nor `"0"`.
fn truthy_string(input: &Map<String, Value>, key: &str) -> Option<String> {
    input::string(input, key).filter(|value| !value.is_empty() && value != "0")
}

/// The `flow` each run is loaded with: a few columns, with its workspace and team ids.
async fn run_flows(runs: &[FlowRun]) -> laravel::Result<HashMap<String, Value>> {
    let mut flow_ids: Vec<&str> = runs.iter().map(|run| run.flow_id.as_str()).collect();
    flow_ids.sort_unstable();
    flow_ids.dedup();
    if flow_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let flows = Flow::query().filter(Flow::id.is_in(flow_ids)).get().await?;

    Ok(flows
        .iter()
        .map(|flow| {
            let mut attributes = flow_serialization::flow_columns(flow, RUN_FLOW_COLUMNS);
            attributes.insert("library_locked".to_owned(), Value::Bool(false));
            attributes.insert(
                "workspace".to_owned(),
                json!({ "id": flow.workspace_id, "icon_url": null }),
            );
            attributes.insert(
                "team".to_owned(),
                flow.team_id
                    .as_ref()
                    .map_or(Value::Null, |team_id| json!({ "id": team_id })),
            );
            (flow.id.clone(), Value::Object(attributes))
        })
        .collect())
}
