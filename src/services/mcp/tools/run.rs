use std::collections::HashMap;
use std::sync::LazyLock;

use laravel::db::{self, col};
use laravel::str::Uuid;
use regex::Regex;
use serde_json::{Map, Value, json};

use super::{McpToolCall, McpToolOutput, McpTools, arguments, invalid, resolver};
use crate::http::errors::RunUnauthorized;
use crate::models::{Flow, FlowRun, Workspace};
use crate::policies::Ability;
use crate::proprietary::models::WorkspaceTeam;
use crate::services::flow::serialization as flow_serialization;
use crate::services::runs::dispatcher::DispatchOptions;
use crate::services::runs::serialization::{self, Projection, RUN_COLUMNS};
use crate::services::runs::{runner, search};
use crate::services::runtime::signals::{self, SignalResult};
use crate::support::coerce;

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

static WAIT_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
        .expect("the wait identifier pattern is valid")
});

/// Registers the run tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let identifier = json!({ "type": "string", "description": "Flow ID." });
    let run_properties = json!({
        "flow_id": identifier,
        "run_id": { "type": "integer", "minimum": 1 },
    });
    let flags = json!({
        "include_logs": { "type": "boolean" },
        "include_code": { "type": "boolean" },
    });

    tools.add(
        "search_runs",
        "Search MCP-enabled flow runs using Runs page filters.",
        json!({
            "type": "object",
            "properties": {
                "flow_id": identifier,
                "query": { "type": "string" },
                "flow_search": { "type": "string" },
                "statuses": { "type": "array", "items": { "type": "string", "enum": search::STATUSES } },
                "status": { "type": "string", "enum": search::STATUSES },
                "date_from": { "type": "string" },
                "date_to": { "type": "string" },
                "legend": { "type": "string" },
                "duration_min_ms": { "type": "integer", "minimum": 0 },
                "duration_max_ms": { "type": "integer", "minimum": 0 },
                "triggered_by": { "type": "string", "pattern": "^user_[A-Za-z0-9]{12}$" },
                "meta_presence": { "type": "string", "enum": ["any", "none"] },
                "meta_predicate": { "type": "string", "enum": ["and", "or"] },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
                "include_logs": { "type": "boolean" },
                "include_code": { "type": "boolean" },
            },
        }),
        search_runs,
    );
    tools.add(
        "list_flow_runs",
        "List recent runs for an MCP-enabled flow.",
        json!({
            "type": "object",
            "required": ["flow_id"],
            "properties": {
                "flow_id": identifier,
                "status": { "type": "string", "enum": search::STATUSES },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
                "include_logs": { "type": "boolean" },
                "include_code": { "type": "boolean" },
            },
        }),
        list_runs,
    );
    tools.add(
        "run_flow",
        "Run an MCP-enabled flow. Call get_flow_details first to inspect default_inputs, called Flow Inputs in the editor. These defaults are shared across all users and trigger types. The optional input object contains values for this run only and overrides default_inputs with the same top-level key; omitted keys keep their configured defaults.",
        json!({
            "type": "object",
            "required": ["flow_id"],
            "properties": {
                "flow_id": identifier,
                "input": {
                    "type": "object",
                    "additionalProperties": true,
                    "description": "Per-run Flow Input values. Each provided top-level key overrides the corresponding value from the flow's default_inputs for this run only.",
                },
            },
        }),
        execute,
    );
    tools.add(
        "get_run",
        "Get an MCP-enabled flow run, optionally including logs and code.",
        json!({
            "type": "object",
            "required": ["flow_id", "run_id"],
            "properties": merged(&run_properties, &flags),
        }),
        get_run,
    );
    tools.add(
        "get_run_result",
        "Get the result output for an MCP-enabled flow run.",
        json!({
            "type": "object",
            "required": ["flow_id", "run_id"],
            "properties": run_properties,
        }),
        get_result,
    );
    tools.add(
        "continue_human_validation",
        "Continue a running flow waiting for human validation.",
        json!({
            "type": "object",
            "required": ["flow_id", "run_id", "wait_id"],
            "properties": merged(&run_properties, &json!({ "wait_id": { "type": "string", "format": "uuid" } })),
        }),
        continue_run,
    );

    Ok(())
}

async fn search_runs(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let limit = arguments::integer(arguments, "limit", 20).clamp(1, 100);
    let mut filters = arguments.clone();
    if arguments.get("query").is_some_and(coerce::truthy) && !arguments.get("flow_search").is_some_and(coerce::truthy) {
        filters.insert("flow_search".to_owned(), arguments["query"].clone());
    }

    let exposed_flows = db::table("flows")
        .select(["flows.id"])
        .filter(col("flows.available_in_mcp").eq(true));
    let mut query = search::visible_runs(&context.user, Some(&context.workspace.id))
        .await?
        .filter(FlowRun::flow_id.is_in(exposed_flows));
    let identifier = arguments::string(arguments, "flow_id", "");
    let identifier = coerce::trim(&identifier);
    if !identifier.is_empty() {
        let flow = resolver::flow(identifier, context, true).await?;
        query = query.filter(FlowRun::flow_id.eq(&flow.id));
    }
    for condition in search::filter_conditions(&Value::Object(filters)).await? {
        query = query.filter(condition);
    }
    let runs = query.limit(limit as u64).get().await?;

    let mut output = McpToolOutput::new();
    output.insert("runs".to_owned(), Value::Array(client_runs(&runs, arguments).await?));

    Ok(output)
}

async fn list_runs(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let identifier = arguments::string(arguments, "flow_id", "");
    let flow = resolver::flow(coerce::trim(&identifier), context, true).await?;
    let mut query = search::visible_runs(&context.user, Some(&context.workspace.id))
        .await?
        .filter(FlowRun::flow_id.eq(&flow.id));
    if let Some(status) = arguments
        .get("status")
        .filter(|status| coerce::truthy(status))
        .and_then(coerce::scalar_string)
    {
        query = query.filter(FlowRun::status.eq(status));
    }
    let limit = arguments::integer(arguments, "limit", 20).clamp(1, 100);
    let runs = query.limit(limit as u64).get().await?;

    let mut output = McpToolOutput::new();
    output.insert("runs".to_owned(), Value::Array(client_runs(&runs, arguments).await?));

    Ok(output)
}

async fn execute(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let identifier = arguments::string(arguments, "flow_id", "");
    let mut flow = resolver::flow(coerce::trim(&identifier), context, true).await?;
    let input: Map<String, Value> = match arguments.get("input") {
        Some(input) if coerce::is_array(input) => coerce::array_entries(input)
            .into_iter()
            .map(|(key, value)| (key, value.clone()))
            .collect(),
        _ => Map::new(),
    };

    let options = DispatchOptions {
        input,
        trigger_type: "api".to_owned(),
        ..DispatchOptions::default()
    };
    let run = match runner::dispatch(&mut flow, &context.user, options).await {
        Ok(run) => run,
        Err(error) if error.is::<RunUnauthorized>() => {
            return Err(invalid("flow_id", &error.to_string()));
        }
        Err(error) => return Err(error),
    };

    let mut output = McpToolOutput::new();
    output.insert("run_id".to_owned(), json!(run.id));
    output.insert("flow_id".to_owned(), json!(flow.id));
    output.insert("status".to_owned(), json!(run.status));

    Ok(output)
}

async fn get_run(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let (_, run) = resolver::run(arguments, &call.context, Ability::View).await?;
    let visible = visible_columns(arguments);
    let mut data = serialization::client_run(&run, Projection::list(RUN_COLUMNS).visible(&visible)).await?;
    if let Value::Object(attributes) = &mut data {
        if let Some(trigger) = attributes.get_mut("trigger")
            && let Some(id) = trigger.get("id").cloned()
        {
            *trigger = json!({ "id": id });
        }
        let wait_id = run.runtime_wait_id.map(|wait_id| wait_id.to_string());
        attributes.insert("waiting_for_human_validation".to_owned(), json!(wait_id.is_some()));
        attributes.insert("human_validation_wait_id".to_owned(), json!(wait_id));
    }

    let mut output = McpToolOutput::new();
    output.insert("run".to_owned(), data);

    Ok(output)
}

async fn get_result(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let (_, run) = resolver::run(&call.arguments, &call.context, Ability::View).await?;
    let mut attributes =
        serialization::client_array(&run, Projection::list(&["output", "error_message"]).without_relations());

    let mut output = McpToolOutput::new();
    output.insert("run_id".to_owned(), json!(run.id));
    output.insert("status".to_owned(), json!(run.status));
    output.insert(
        "output".to_owned(),
        attributes.shift_remove("output").unwrap_or(Value::Null),
    );
    output.insert(
        "error_message".to_owned(),
        attributes.shift_remove("error_message").unwrap_or(Value::Null),
    );
    output.insert("duration_ms".to_owned(), json!(run.duration_ms));

    Ok(output)
}

async fn continue_run(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let (_, run) = resolver::run(arguments, &call.context, Ability::ContinueRun).await?;
    let wait_id = arguments::string(arguments, "wait_id", "");
    let wait_id = coerce::trim(&wait_id);
    let wait_id = match wait_id.parse::<Uuid>() {
        Ok(parsed) if WAIT_ID.is_match(wait_id) => parsed,
        _ => return Err(invalid("wait_id", "A valid wait identifier is required.")),
    };

    let result = signals::request_continuation(run.id, wait_id).await?;
    if result != SignalResult::Accepted {
        return Err(invalid(
            "wait_id",
            if result == SignalResult::Inactive {
                "Run is not active."
            } else {
                "Run is not waiting for this validation request."
            },
        ));
    }

    let mut output = McpToolOutput::new();
    output.insert("run_id".to_owned(), json!(run.id));
    output.insert("status".to_owned(), json!(run.status));
    output.insert("continue_requested".to_owned(), json!(true));

    Ok(output)
}

/// Runs as the search returns them; the flow relation sits before the trigger relation.
async fn client_runs(runs: &[FlowRun], arguments: &Map<String, Value>) -> laravel::Result<Vec<Value>> {
    let visible = visible_columns(arguments);
    let mut columns = search::SEARCH_COLUMNS.to_vec();
    columns.extend(visible.iter().copied());
    let serialized = serialization::client_runs(runs, Projection::list(&columns).visible(&visible)).await?;
    let flows = run_flows(runs).await?;

    Ok(serialized
        .into_iter()
        .zip(runs)
        .map(|(mut array, run)| {
            if let Value::Object(attributes) = &mut array {
                let trigger = attributes.shift_remove("trigger").unwrap_or(Value::Null);
                attributes.insert(
                    "flow".to_owned(),
                    flows.get(&run.flow_id).cloned().unwrap_or(Value::Null),
                );
                attributes.insert("trigger".to_owned(), trigger);
            }
            array
        })
        .collect())
}

fn visible_columns(arguments: &Map<String, Value>) -> Vec<&'static str> {
    let mut visible = Vec::new();
    if arguments.get("include_logs").is_some_and(coerce::truthy) {
        visible.extend(["console_logs", "action_logs"]);
    }
    if arguments.get("include_code").is_some_and(coerce::truthy) {
        visible.push("code_snapshot");
    }

    visible
}

/// The flow of each run, loaded with the columns and relations the runs search projects.
async fn run_flows(runs: &[FlowRun]) -> laravel::Result<HashMap<String, Value>> {
    let mut flow_ids: Vec<String> = runs.iter().map(|run| run.flow_id.clone()).collect();
    flow_ids.sort();
    flow_ids.dedup();
    if flow_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let flows = Flow::query().filter(Flow::id.is_in(flow_ids)).get().await?;
    let mut workspace_ids: Vec<String> = flows.iter().map(|flow| flow.workspace_id.clone()).collect();
    workspace_ids.sort();
    workspace_ids.dedup();
    let mut team_ids: Vec<String> = flows.iter().filter_map(|flow| flow.team_id.clone()).collect();
    team_ids.sort();
    team_ids.dedup();
    let workspaces = Workspace::query()
        .filter(Workspace::id.is_in(workspace_ids))
        .pluck(Workspace::id)
        .await?;
    let teams = if team_ids.is_empty() {
        Vec::new()
    } else {
        WorkspaceTeam::query()
            .filter(WorkspaceTeam::id.is_in(team_ids))
            .pluck(WorkspaceTeam::id)
            .await?
    };

    Ok(flows
        .iter()
        .map(|flow| {
            let mut attributes = flow_serialization::flow_columns(flow, RUN_FLOW_COLUMNS);
            attributes.insert("library_locked".to_owned(), Value::Bool(false));
            attributes.insert(
                "workspace".to_owned(),
                if workspaces.contains(&flow.workspace_id) {
                    json!({ "id": flow.workspace_id, "icon_url": null })
                } else {
                    Value::Null
                },
            );
            attributes.insert(
                "team".to_owned(),
                match &flow.team_id {
                    Some(team_id) if teams.contains(team_id) => json!({ "id": team_id }),
                    _ => Value::Null,
                },
            );
            (flow.id.clone(), Value::Object(attributes))
        })
        .collect())
}

fn merged(base: &Value, extra: &Value) -> Value {
    let mut properties = base.as_object().cloned().unwrap_or_default();
    if let Some(extra) = extra.as_object() {
        properties.extend(extra.clone());
    }

    Value::Object(properties)
}
