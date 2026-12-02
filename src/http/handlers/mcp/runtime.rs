use laravel::prelude::*;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::http::middleware::runner_capability::RunnerCapability;
use crate::models::{Flow, FlowRun, McpCredential, User};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};
use crate::proprietary::policies::McpCredentialPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::mcp::{client, credential as credential_config};

const MAX_EXPOSED_TOOLS: usize = 256;

#[laravel::input]
#[validate(anyone)]
pub struct ListTools {
    #[validate(required, max_length(255))]
    #[serde(rename = "nodeId")]
    node_id: String,
    #[validate(required, max_length(255))]
    #[serde(rename = "credentialId")]
    credential_id: String,
    #[validate(required)]
    tools: ToolSelection,
    #[validate(required, min_value(1), max_value(900000))]
    timeout: i64,
}

#[laravel::input]
#[validate(anyone)]
pub struct CallTool {
    #[validate(required, max_length(255))]
    #[serde(rename = "nodeId")]
    node_id: String,
    #[validate(required, max_length(255))]
    #[serde(rename = "credentialId")]
    credential_id: String,
    #[validate(required)]
    tools: ToolSelection,
    #[validate(required, min_value(1), max_value(900000))]
    timeout: i64,
    #[validate(required, max_length(255))]
    tool: String,
    arguments: Option<Value>,
    #[validate(json, max_length(1000000))]
    arguments_json: Option<String>,
}

#[laravel::input]
pub struct ToolSelection {
    #[validate(required, one_of("all", "selected", "except"))]
    mode: String,
    #[validate(max_items(500), distinct, each(max_length(255)))]
    names: Option<Vec<String>>,
}

impl ToolSelection {
    fn allows(&self, tool: &str) -> bool {
        let listed = self
            .names
            .as_deref()
            .unwrap_or_default()
            .iter()
            .any(|name| name == tool);
        match self.mode.as_str() {
            "selected" => listed,
            "except" => !listed,
            _ => true,
        }
    }
}

/// `POST /internal/runner/mcp/tools`: the tools of the AI node's MCP server, named for the model.
pub async fn tools(
    RunnerCapability { run, .. }: RunnerCapability,
    Valid(input): Valid<ListTools>,
) -> laravel::Result<Json<Value>> {
    assert_available().await?;
    let (flow, actor) = runtime_context(&run).await?;
    let credential = credential(&input.credential_id, &flow, &actor).await?;
    let config = credential_config::config(&credential).await?;
    let endpoint = credential_config::required_endpoint(&config)?;
    let transport = credential_config::transport(&config);
    let session_key = session_key(&run, &input.node_id, &credential, transport, &endpoint)?;

    let tools: Vec<Value> = client::list_tools(
        &endpoint,
        transport,
        Some(&credential),
        input.timeout,
        Some(&session_key),
    )
    .await?
    .into_iter()
    .filter(|tool| input.tools.allows(tool["name"].as_str().unwrap_or_default()))
    .collect();
    if tools.len() > MAX_EXPOSED_TOOLS {
        return Err(laravel::abort_with(
            422,
            "An AI node cannot expose more than 256 MCP tools.",
        ));
    }

    let prefix = tool_prefix(&input.node_id);
    let projected: Vec<Value> = tools
        .into_iter()
        .map(|tool| {
            let name = tool["name"].as_str().unwrap_or_default();
            json!({
                "name": exposed_tool_name(&prefix, name),
                "sourceName": name,
                "serverNodeId": input.node_id,
                "credentialName": credential.name,
                "description": tool["description"],
                "inputSchema": tool["inputSchema"],
            })
        })
        .collect();

    Ok(Json(json!({
        "tools": projected,
        "runId": run.id,
    })))
}

/// `POST /internal/runner/mcp/call`: calls one enabled tool of the AI node's MCP server.
pub async fn call(
    RunnerCapability { run, .. }: RunnerCapability,
    Valid(input): Valid<CallTool>,
) -> laravel::Result<Json<Value>> {
    assert_available().await?;
    let (flow, actor) = runtime_context(&run).await?;
    let credential = credential(&input.credential_id, &flow, &actor).await?;
    let config = credential_config::config(&credential).await?;
    let endpoint = credential_config::required_endpoint(&config)?;
    let transport = credential_config::transport(&config);
    if !input.tools.allows(&input.tool) {
        return Err(laravel::abort_with(422, "The MCP tool is not enabled for this node."));
    }

    let arguments = match &input.arguments_json {
        Some(arguments_json) => match serde_json::from_str::<Value>(arguments_json) {
            Ok(Value::Object(arguments)) => arguments,
            _ => return Err(laravel::abort_with(422, "MCP tool arguments must be a JSON object.")),
        },
        None => match input.arguments {
            Some(Value::Object(arguments)) => arguments,
            _ => Map::new(),
        },
    };
    let session_key = session_key(&run, &input.node_id, &credential, transport, &endpoint)?;
    let result = client::call_tool(
        &endpoint,
        transport,
        Some(&credential),
        &input.tool,
        arguments,
        input.timeout,
        Some(&session_key),
    )
    .await?;

    Ok(Json(json!({ "result": result })))
}

async fn assert_available() -> laravel::Result<()> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    feature_flags::abort_if_disabled("ai_enabled").await
}

/// The active run's flow and the user it acts for.
async fn runtime_context(run: &FlowRun) -> laravel::Result<(Flow, User)> {
    if run.status != "running" {
        return Err(laravel::abort_with(409, "The flow run is not active."));
    }
    let flow = Flow::find(&run.flow_id).await?;
    let actor = match &run.triggered_by {
        Some(user_id) => User::find(user_id.clone()).await?,
        None => None,
    };

    match (flow, actor) {
        (Some(flow), Some(actor)) => Ok((flow, actor)),
        _ => Err(laravel::abort(403)),
    }
}

/// The active MCP credential the run's actor may use in the flow's workspace.
async fn credential(credential_id: &str, flow: &Flow, actor: &User) -> laravel::Result<McpCredential> {
    let context = AuthorizationContext::for_workspace(actor, &flow.workspace_id).await?;
    let credential = McpCredential::query()
        .filter(McpCredential::id.eq(credential_id))
        .filter(McpCredential::workspace_id.eq(&flow.workspace_id))
        .filter(McpCredential::is_active.eq(true))
        .filter(McpCredential::stale.eq(false))
        .filter(shared_use(&context, &SharedColumns::of("mcp_credentials")))
        .first()
        .await?;
    let Some(credential) = credential else {
        return Err(laravel::abort_with(404, "MCP credential not found or not available."));
    };
    laravel::abort_unless(actor.can(McpCredentialPolicy::r#use, &credential).await?, 403)?;

    Ok(credential)
}

fn tool_prefix(node_id: &str) -> String {
    let prefix = replace_unsafe(node_id);
    let prefix = if prefix.is_empty() { "mcp".to_owned() } else { prefix };

    prefix.trim_matches('_').to_owned()
}

/// A model-safe tool name, unique per server node through a hash of the original name.
fn exposed_tool_name(prefix: &str, tool: &str) -> String {
    let safe_tool = replace_unsafe(tool);
    let safe_tool = if safe_tool.is_empty() { "tool" } else { &safe_tool };
    let base = format!("{prefix}_{safe_tool}");
    let base = match base.trim_matches('_') {
        "" => "mcp_tool",
        base => base,
    };
    let suffix = &hex::encode(Sha256::digest(format!("{prefix}\0{tool}").as_bytes()))[..8];
    let truncated: String = base.bytes().take(55).map(char::from).collect();

    format!("{truncated}_{suffix}")
}

/// `preg_replace('/[^A-Za-z0-9_-]+/', '_', ...)`.
fn replace_unsafe(value: &str) -> String {
    let mut replaced = String::with_capacity(value.len());
    let mut in_run = false;
    for character in value.chars() {
        if character.is_ascii_alphanumeric() || character == '_' || character == '-' {
            replaced.push(character);
            in_run = false;
        } else if !in_run {
            replaced.push('_');
            in_run = true;
        }
    }

    replaced
}

/// Keeps one MCP session per run, AI node and server connection.
fn session_key(
    run: &FlowRun,
    node_id: &str,
    credential: &McpCredential,
    transport: &str,
    endpoint: &str,
) -> laravel::Result<String> {
    let identity = json!({
        "node": node_id,
        "transport": transport,
        "endpoint": endpoint,
        "authentication": credential.authentication,
        "credential": credential.id,
    });

    Ok(format!("{}:{}", run.id, php_json(&identity)?))
}

/// `json_encode` without flags: slashes and non-ASCII characters escaped.
fn php_json(value: &Value) -> laravel::Result<String> {
    let encoded = serde_json::to_string(value)?;
    let mut escaped = String::with_capacity(encoded.len());
    for character in encoded.chars() {
        match character {
            '/' => escaped.push_str("\\/"),
            character if !character.is_ascii() => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    escaped.push_str(&format!("\\u{unit:04x}"));
                }
            }
            character => escaped.push(character),
        }
    }

    Ok(escaped)
}
