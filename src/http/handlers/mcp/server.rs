// The replay artifact downloads in this file implement paid Puppetflow features and are licensed under
// the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::{Response, StatusCode};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::http::middleware::McpAccess;
use crate::models::{Flow, FlowRun, User};
use crate::policies::FlowRunPolicy;
use crate::proprietary::policies::FlowPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::branding;
use crate::services::mcp::tool_service;
use crate::services::mcp::tools::McpToolContext;
use crate::services::storage::paths::RunPaths;
use crate::services::storage::responses;

const FULL_TEXT_TOOLS: [&str; 2] = ["get_flow_source", "get_snippet_source"];
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-03-26", "2025-06-18", "2025-11-25"];
const INSTRUCTIONS: &str = "When creating a flow or snippet, prefer write_nodal_flow or write_nodal_snippet. Use a code writer only when the user explicitly requests code, JavaScript, or code mode. Query get_nodal_catalog for complete definitions of each needed capability; without a query it returns a paginated compact index. Use the direct resource tools for Data Tables, Mailboxes, Notification Channels, Media Library assets and folders, and AI Models instead of creating or running a flow to inspect them. Upload media with upload_media_asset using raw base64 content. Resource tools enforce the connected user permissions and never return provider credentials.";

/// The JSON-RPC endpoint of the MCP server: `initialize`, `tools/list` and `tools/call`.
pub async fn handle(
    access: McpAccess,
    Authenticated(user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Response> {
    if !accepts_request(&request) {
        return Ok((
            StatusCode::NOT_ACCEPTABLE,
            Json(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32600, "message": "Unsupported MCP request headers." },
            })),
        )
            .into_response());
    }

    let payload = match request.json::<Value>() {
        Ok(Value::Object(payload)) => payload,
        _ => Map::new(),
    };
    let method = payload.get("method").and_then(Value::as_str);
    if payload.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || method.is_none() {
        return Ok(error(
            payload.get("id").cloned().unwrap_or(Value::Null),
            -32600,
            "Invalid Request",
        ));
    }

    let id = payload.get("id").cloned().unwrap_or(Value::Null);
    let method = method.unwrap_or_default();
    let params = match payload.get("params") {
        Some(Value::Object(params)) => params.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        _ => Map::new(),
    };

    if id.is_null() {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    if method != "initialize" && !supports_protocol_header(&request) {
        return Ok(error(id, -32600, "Unsupported MCP-Protocol-Version header."));
    }

    let result = match method {
        "initialize" => initialize(&params).await.map(Some),
        "tools/list" => tool_service::list_tools()
            .await
            .map(|tools| Some(json!({ "tools": tools }))),
        "tools/call" => call_tool(&access, user, &params).await.map(Some),
        _ => Ok(None),
    };

    Ok(match result {
        Ok(Some(result)) => json_response(json!({ "jsonrpc": "2.0", "id": id, "result": result })),
        Ok(None) => error(id, -32601, "Method not found"),
        Err(failure) => match first_message(&failure) {
            Some(message) => error(id, -32602, &message),
            None => {
                laravel::report(failure);
                error(id, -32603, "Internal error")
            }
        },
    })
}

#[derive(Deserialize)]
pub struct ArtifactParams {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    filename: String,
}

pub async fn download_artifact(
    access: McpAccess,
    Authenticated(user): Authenticated<User>,
    flow_run: FlowRun,
    Params(params): Params<ArtifactParams>,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("recording_enabled").await?;
    authorize_artifact_access(&access, &user, &params.id, &flow_run).await?;
    laravel::abort_unless(matches!(params.kind.as_str(), "screenshots" | "downloads"), 404)?;

    let paths = RunPaths::of(&flow_run).await?;
    responses::make_for_run(&flow_run, &paths, &params.kind, &params.filename)
        .await?
        .or_abort(404)
}

#[derive(Deserialize)]
pub struct RecordingParams {
    id: String,
}

pub async fn download_recording(
    access: McpAccess,
    Authenticated(user): Authenticated<User>,
    flow_run: FlowRun,
    Params(params): Params<RecordingParams>,
) -> laravel::Result<Response> {
    recording(&access, &user, &params.id, &flow_run, false).await
}

pub async fn download_recording_lastshot(
    access: McpAccess,
    Authenticated(user): Authenticated<User>,
    flow_run: FlowRun,
    Params(params): Params<RecordingParams>,
) -> laravel::Result<Response> {
    recording(&access, &user, &params.id, &flow_run, true).await
}

async fn recording(
    access: &McpAccess,
    user: &User,
    flow_id: &str,
    run: &FlowRun,
    lastshot: bool,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("recording_enabled").await?;
    authorize_artifact_access(access, user, flow_id, run).await?;

    let paths = RunPaths::of(run).await?;
    responses::make_recording(run, &paths, lastshot).await?.or_abort(404)
}

async fn authorize_artifact_access(
    access: &McpAccess,
    user: &User,
    flow_id: &str,
    run: &FlowRun,
) -> laravel::Result<()> {
    let flow = Flow::query()
        .filter(Flow::workspace_id.eq(&access.workspace.id))
        .filter(Flow::id.eq(flow_id))
        .first()
        .await?
        .ok_or_else(|| laravel::abort_with(404, "No query results for model [App\\Models\\Flow]."))?;

    laravel::abort_unless(flow.available_in_mcp && user.can(FlowPolicy::view, &flow).await?, 403)?;
    laravel::abort_unless(run.flow_id == flow.id, 404)?;
    user.authorize(FlowRunPolicy::view, run).await?;

    Ok(())
}

async fn initialize(params: &Map<String, Value>) -> laravel::Result<Value> {
    let requested = params.get("protocolVersion").and_then(Value::as_str);
    let protocol_version = requested
        .filter(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(version))
        .unwrap_or(SUPPORTED_PROTOCOL_VERSIONS[SUPPORTED_PROTOCOL_VERSIONS.len() - 1]);

    Ok(json!({
        "protocolVersion": protocol_version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": branding::current().await?.name,
            "version": "1.0.0",
        },
        "instructions": INSTRUCTIONS,
    }))
}

async fn call_tool(access: &McpAccess, user: User, params: &Map<String, Value>) -> laravel::Result<Value> {
    let name = match params.get("name") {
        Some(Value::String(name)) => name.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(true)) => "1".to_owned(),
        _ => String::new(),
    };
    let arguments = match params.get("arguments") {
        Some(Value::Object(arguments)) => arguments.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        _ => Map::new(),
    };
    if name.is_empty() {
        return Err(InvalidInput::new().with("name", "Tool name is required.").into());
    }

    let context = McpToolContext {
        user,
        workspace: access.workspace.clone(),
        setting: access.setting.clone(),
        artifact_route_name: access.artifact_route_name,
        server_path: access.server_path.clone(),
    };
    let payload = match tool_service::call(&name, arguments, context).await {
        Ok(payload) => payload,
        Err(failure) => {
            return Ok(match first_message(&failure) {
                Some(message) => tool_error(&message),
                None => {
                    laravel::report(failure);
                    tool_error("Puppetflow could not complete this tool call.")
                }
            });
        }
    };

    Ok(json!({
        "content": [{ "type": "text", "text": tool_text(&name, &payload) }],
        "structuredContent": payload,
    }))
}

fn tool_text(name: &str, payload: &Map<String, Value>) -> String {
    if let Ok(json) = serde_json::to_string(payload)
        && (FULL_TEXT_TOOLS.contains(&name) || json.len() <= 12_000)
    {
        return json;
    }

    let keys: Vec<&str> = payload.keys().map(String::as_str).collect();
    let fields = if keys.is_empty() {
        String::new()
    } else {
        format!(" Structured result fields: {}.", keys.join(", "))
    };

    format!("{name} completed successfully.{fields}")
}

fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true,
    })
}

/// The first validation message of an error, when it is a validation failure.
fn first_message(error: &laravel::Error) -> Option<String> {
    error
        .downcast_ref::<InvalidInput>()
        .and_then(|invalid| invalid.errors().values().flatten().next().cloned())
}

fn error(id: Value, code: i64, message: &str) -> Response {
    json_response(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
}

fn json_response(body: Value) -> Response {
    Json(body).into_response()
}

fn accepts_request(request: &Request) -> bool {
    let content_type = request.header("content-type").unwrap_or_default().to_lowercase();
    if !content_type.starts_with("application/json") {
        return false;
    }

    let accept = request.header("accept").unwrap_or("*/*").to_lowercase();
    if accept != "*/*" && !accept.contains("application/json") {
        return false;
    }

    match request.header("origin").filter(|origin| !origin.is_empty()) {
        None => true,
        Some(origin) => origin.to_lowercase().trim_end_matches('/') == request.origin().to_lowercase(),
    }
}

fn supports_protocol_header(request: &Request) -> bool {
    request
        .header("mcp-protocol-version")
        .is_none_or(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(&version))
}
