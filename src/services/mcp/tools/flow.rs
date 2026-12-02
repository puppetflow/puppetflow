use laravel::auth::Authorizable;
use laravel::db::{self, col};
use laravel::model::create;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use super::arguments::{self, McpArguments};
use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, invalid, nodal_schema, resolver};
use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowVersion, Folder};
use crate::proprietary::authorization::visibility;
use crate::proprietary::policies::FlowPolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::vault::values::php_json;
use crate::rules::{NodalGraphContext, nodal_catalog_entries, validate_nodal_graph};
use crate::services::flow::attributes::{self, Field};
use crate::services::flow::serialization::{date, is_library_locked};
use crate::services::flow::{nodal_catalog, persistence, settings_update, write};
use crate::services::mcp::authoring_projection::{self, KINDS, ResourceQuery};
use crate::support::coerce;

const CODE_WRITER_DESCRIPTION: &str = r#"Create or update a Puppetflow JavaScript flow. Use this tool only when the user explicitly asks for code, JavaScript, or code mode. For every general request to create a flow, prefer write_nodal_flow. Omit flow_id to create and provide name. To update, first call get_flow_source, then provide flow_id and its exact content_updated_at.

The source must define `async function run($page, $input, $context, $client)`; the last two parameters are optional. `$page` is a Puppeteer Page, `$context` holds run metadata (run_id, flow_id, meta), `$client` is the CDP session, and `$input` contains the flow's shared default_inputs merged with values supplied for the current run; current-run values override defaults with the same top-level key. In the Flow Editor, default_inputs are shown as Flow Inputs. Use `$input.key` for configurable values instead of hardcoding values that callers may need to change. When updating a flow, call get_flow_details to inspect its existing default_inputs. Use Puppetflow runtime helpers directly (for example `$gotoUrl`, `$loginRemember`, `$selectOneElement`, `$clickElement`, `$fillInput`, `$screenshot`, and `$generateResponseSuccess`). Query get_nodal_catalog with mode "code" for each needed capability to retrieve exact helper names, signatures, parameter descriptions, and return values; browse its paginated compact index only when discovery is needed. Call list_flow_resources when the flow needs workspace resources such as variables, AI models, channels, Data Tables, mailbox watchers, or snippets. Await browser actions and every helper that returns a Promise. Return a Puppetflow response, normally `$generateResponseSuccess("message", data)`; let errors throw unless the flow has a deliberate recovery path. Never import packages, create a browser, close `$page`, embed credentials, or invent resource IDs.

Minimal source:
async function run($page, $input) {
    await $gotoUrl($input.url);
    return $generateResponseSuccess('Flow completed');
}

New flows are automatically available to MCP clients. On update, available_in_mcp can change that state. is_published is optional; omitting it preserves the current publication state, true publishes this exact content, and false unpublishes it."#;

const NODAL_WRITER_DESCRIPTION: &str = r#"Create or update a Puppetflow visual flow from a nodal JSON graph. This is the default and preferred tool whenever the user asks to create a flow. Use write_code_flow only when the user explicitly requests code, JavaScript, or code mode. Omit flow_id to create and provide name. To update, first call get_flow_source, then provide flow_id and its exact content_updated_at. Puppetflow validates the graph and compiles the JavaScript server-side; do not provide generated code.

Query get_nodal_catalog with mode "nodal" for each needed capability before constructing the graph; browse its paginated compact index only when discovery is needed. Flow Inputs are stored as default_inputs: a shared JSON object merged into every run, with current-run values overriding defaults that use the same top-level key. In nodal values, reference configurable inputs with expressions such as `{{ $run.$input.url }}` instead of hardcoding values callers may need to change. Each node produces cumulative state: object results are merged into `$run`, while scalar and array results are available as `$run.$result`. Use `$nodes.last` for the latest state and `$('Node label')` for a specific node's state. When updating a flow, call get_flow_details to inspect its existing default_inputs. Use exact catalog node names, required parameter keys, value types, defaults, options, and output port IDs. Call list_flow_resources when the graph needs workspace resources such as variables, AI models, channels, Data Tables, mailbox watchers, proxies, or snippets, and use only returned IDs. Every flow has canonical RUN and TERMINATE system nodes. Connect the main sequence from RUN; connect independent cleanup steps from TERMINATE. When adding a TERMINATE branch, set finally_enabled to true in this call or use update_flow_settings, otherwise the branch remains disabled. Ordinary edges default to sourcePort "output" and targetPort "input". If / Else branches use "true" and "false". Loop uses "loop" and "done". Callback ports use the exact `flow-*` ID from the catalog. Keep branches structured and converge them through Merge where needed. Node and edge IDs must be unique, edges cannot cross private-function scopes, and coordinates must be numeric.

Minimal graph:
{"nodes":[{"id":"__system_run","name":"RUN","system":"run","x":0,"y":0,"values":{}},{"id":"step_1","name":"$gotoUrl","x":320,"y":0,"values":{"url":{"mode":"expression","value":"{{ $run.$input.url }}"}}},{"id":"__system_terminate","name":"TERMINATE","system":"terminate","x":0,"y":400,"values":{}}],"edges":[{"id":"run_to_step","sourceNodeId":"__system_run","targetNodeId":"step_1","sourcePort":"output","targetPort":"input"}]}

For private functions, the FUNCTION declaration node uses system "function", name "FUNCTION", and an id equal to scopeId; all nodes in that function use the same scopeId. Calls use localFunctionId and callArguments. Snippet nodes use the exact $$ name and arguments returned by get_nodal_catalog or list_flow_resources. New flows are automatically available to MCP clients. On update, available_in_mcp can change that state. is_published follows the same preserve/true/false behavior as write_code_flow."#;

/// Registers the flow tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let identifier = json!({ "type": "string", "description": "Flow ID." });
    let queues = laravel::config().section::<Puppetflow>().queues_counter;
    let timestamp = json!({ "type": "string", "description": "Exact timestamp returned by get_flow_source." });

    tools.add(
        "search_flows",
        "Search flows visible to the connected user in this workspace.",
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "name": { "type": "string" },
                "flow_type": { "type": "string", "enum": ["code", "nodal"] },
                "type": { "type": "string", "enum": ["code", "nodal"] },
                "folder_id": { "type": "string", "description": "Folder ID." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
            },
        }),
        search,
    );
    tools.add(
        "get_flow_details",
        "Get safe details for an MCP-enabled flow, including its default_inputs (called Flow Inputs in the editor). Flow Inputs are a shared JSON object configured on the flow and merged into every run, including manual, webhook, cron, API, and MCP runs. Values supplied by a specific run override default_inputs with the same top-level key. Flow code reads them through $input.key, while nodal expressions use {{ $run.$input.key }}. Treat default_inputs as the flow's reusable input defaults and expected input shape, not as per-user or per-run state.",
        json!({ "type": "object", "required": ["flow_id"], "properties": { "flow_id": identifier } }),
        details,
    );
    tools.add(
        "get_flow_source",
        "Get the source code and complete nodal graph for an MCP-enabled flow.",
        json!({ "type": "object", "required": ["flow_id"], "properties": { "flow_id": identifier } }),
        source,
    );
    tools.add(
        "list_flow_versions",
        "List the published version snapshots of a flow, newest first. The editable draft is returned by get_flow_source and is not itself a version.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id"],
            "properties": { "flow_id": identifier },
        }),
        versions,
    );
    tools.add(
        "get_flow_version",
        "Get the exact code or nodal graph stored in one published flow version. Use list_flow_versions to find version numbers.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id", "version"],
            "properties": {
                "flow_id": identifier,
                "version": { "type": "integer", "minimum": 1 },
            },
        }),
        version,
    );
    tools.add(
        "restore_flow_version",
        "Replace the editable flow draft with an exact historical version. This does not publish or unpublish the flow. Call get_flow_source first and provide its exact content_updated_at value.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id", "version", "content_updated_at"],
            "properties": {
                "flow_id": identifier,
                "version": { "type": "integer", "minimum": 1 },
                "content_updated_at": timestamp,
            },
        }),
        restore_version,
    );
    tools.add(
        "list_folders",
        "List folders visible to the connected user in this workspace.",
        json!({ "type": "object", "properties": { "search": { "type": "string" } } }),
        folders,
    );
    tools.add(
        "get_flow_creation_options",
        "List allowed visibility scopes, teams, and folders for creating a flow.",
        json!({ "type": "object", "properties": {} }),
        creation_options,
    );
    tools.add(
        "get_nodal_catalog",
        "Always-available Puppetflow framework reference. Returns a compact, paginated node list by default. Provide query to retrieve complete matching definitions before authoring a flow. Use mode code for JavaScript helpers or mode nodal for visual nodes.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "mode": { "type": "string", "enum": ["code", "nodal"], "default": "nodal" },
                "query": { "type": "string", "description": "Optional node name, alias, category, or capability. Matching entries include their complete definitions." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 20, "description": "Page size. Defaults to 20 for the compact index and 5 for complete query results." },
                "cursor": { "type": "string", "description": "Opaque next_cursor value from a previous response." },
            },
        }),
        catalog,
    );
    tools.add(
        "list_flow_resources",
        "List workspace resources the connected user may reference while authoring a flow or snippet, including organizational groups and safe proxy metadata. Resource values, credentials, tokens, destinations, and snippet source are never returned. Provide flow_id to include flow-specific mailbox watchers.",
        json!({
            "type": "object",
            "properties": {
                "flow_id": { "type": "string", "description": "Optional flow context. Required to list mailbox watchers." },
                "kinds": { "type": "array", "items": { "type": "string", "enum": KINDS }, "uniqueItems": true },
                "query": { "type": "string" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 100 },
            },
        }),
        flow_resources,
    );
    tools.add(
        "update_flow_settings",
        "Update runtime settings without replacing flow code or its visual graph. Enable finally_enabled when adding cleanup, notification, or teardown steps to the TERMINATE branch. Use list_flow_resources with kind workspace_proxies before selecting a specific proxy.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id"],
            "anyOf": [
                { "required": ["finally_enabled"] },
                { "required": ["queue_index"] },
                { "required": ["proxy_mode"] },
                { "required": ["workspace_proxy_id"] },
            ],
            "properties": {
                "flow_id": identifier,
                "finally_enabled": { "type": "boolean", "description": "Run the TERMINATE/FINALLY branch after every run, including failures." },
                "queue_index": { "type": ["integer", "null"], "minimum": 1, "maximum": queues },
                "proxy_mode": { "type": "string", "enum": ["none", "auto", "specific"] },
                "workspace_proxy_id": { "type": ["integer", "null"], "description": "Required when proxy_mode is specific. Use an id returned by list_flow_resources." },
            },
        }),
        update_settings,
    );

    let mut code_properties = writer_properties(queues);
    code_properties.insert(
        "code".to_owned(),
        json!({
            "type": "string",
            "description": "Complete JavaScript source defining async function run($page, $input, $context, $client); $context and $client are optional.",
        }),
    );
    tools.add(
        "write_code_flow",
        CODE_WRITER_DESCRIPTION,
        writer_schema("code", code_properties),
        |call| write_flow(call, "code"),
    );

    let mut nodal_properties = writer_properties(queues);
    nodal_properties.insert(
        "finally_enabled".to_owned(),
        json!({
            "type": "boolean",
            "description": "Enable the TERMINATE branch after every run. Creation default: false. Omit during update to preserve the current value.",
        }),
    );
    nodal_properties.insert("nodal_graph".to_owned(), nodal_schema::make("flow"));
    tools.add(
        "write_nodal_flow",
        NODAL_WRITER_DESCRIPTION,
        writer_schema("nodal_graph", nodal_properties),
        |call| write_flow(call, "nodal"),
    );

    tools.add(
        "publish_flow",
        "Publish the current editable flow draft as a new version. Call get_flow_source first and provide its exact content_updated_at value.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id", "content_updated_at"],
            "properties": { "flow_id": identifier, "content_updated_at": timestamp },
        }),
        |call| set_publication(call, true),
    );
    tools.add(
        "unpublish_flow",
        "Unpublish a flow without deleting its version history or editable draft. Call get_flow_source first and provide its exact content_updated_at value.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id", "content_updated_at"],
            "properties": { "flow_id": identifier, "content_updated_at": timestamp },
        }),
        |call| set_publication(call, false),
    );

    Ok(())
}

fn writer_schema(content: &str, properties: Map<String, Value>) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [content],
        "oneOf": [
            { "required": ["name"], "not": { "required": ["flow_id"] } },
            { "required": ["flow_id", "content_updated_at"] },
        ],
        "properties": properties,
    })
}

fn writer_properties(queues: i64) -> Map<String, Value> {
    object(json!({
        "flow_id": { "type": "string", "description": "Existing flow ID for an update. Omit to create." },
        "content_updated_at": { "type": "string", "description": "Exact timestamp returned by get_flow_source. Required for updates." },
        "name": { "type": "string", "maxLength": 128, "description": "Required when creating; optional rename when updating." },
        "description": { "type": ["string", "null"] },
        "visibility": { "type": "string", "enum": ["owner", "workspace", "team"], "description": "Creation default: owner. Omit during update to preserve the current scope." },
        "team_id": { "type": ["string", "null"], "pattern": "^team_[A-Za-z0-9]{12}$" },
        "folder_id": { "type": ["string", "null"], "description": "Personal folder ID." },
        "workspace_folder_id": { "type": ["string", "null"], "description": "Workspace or team folder ID." },
        "is_published": { "type": "boolean", "description": "Creation default: false. On update, omit to preserve, true to publish this content, or false to unpublish. Publishing and unpublishing require their corresponding MCP tools to be enabled." },
        "available_in_mcp": { "type": "boolean", "description": "New flows are always created with this enabled. During update, omit it to preserve the current value." },
        "queue_index": { "type": ["integer", "null"], "minimum": 1, "maximum": queues },
    }))
}

async fn search(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let workspace_id = &context.workspace.id;
    let limit = arguments::integer(&arguments, "limit", 20).clamp(1, 100);
    let mut query = Flow::query()
        .filter(Flow::workspace_id.eq(workspace_id))
        .filter(visibility::flows_for_user(&context.user, Some(workspace_id)).await?);
    if !context.setting.include_unexposed_flow_previews {
        query = query.filter(Flow::available_in_mcp.eq(true));
    }

    let text = trimmed(&arguments, "query");
    if !text.is_empty() {
        let pattern = format!("%{text}%");
        query = query.filter(db::raw!(
            "(flows.name like {pattern} or flows.description like {pattern} or flows.id like {pattern})"
        ));
    }
    let name = trimmed(&arguments, "name");
    if !name.is_empty() {
        let pattern = format!("%{name}%");
        query = query.filter(db::raw!("flows.name like {pattern}"));
    }
    let fallback_type = arguments::string(&arguments, "type", "");
    let flow_type = coerce::trim(&arguments::string(&arguments, "flow_type", &fallback_type)).to_owned();
    if !flow_type.is_empty() {
        query = query.filter(Flow::flow_type.eq(&flow_type));
    }
    let folder_id = trimmed(&arguments, "folder_id");
    if !folder_id.is_empty() {
        let folder_id = resolve_folder_id(&folder_id, &context, "folder_id").await?;
        query = query.filter(Flow::folder_id.eq(&folder_id) | Flow::workspace_folder_id.eq(&folder_id));
    }

    let flows = query.order_by(Flow::name.asc()).limit(limit as u64).get().await?;
    let flows: Vec<Value> = flows
        .iter()
        .map(|flow| {
            json!({
                "id": flow.id,
                "name": flow.name,
                "description": flow.description,
                "flow_type": flow.flow_type,
                "visibility": flow.visibility,
                "team_id": flow.team_id,
                "folder_id": flow.folder_id,
                "workspace_folder_id": flow.workspace_folder_id,
                "is_published": flow.is_published,
                "available_in_mcp": flow.available_in_mcp,
                "updated_at": iso8601(flow.updated_at.as_ref()),
            })
        })
        .collect();

    Ok(object(json!({ "flows": flows })))
}

async fn details(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let flow = resolver::flow(&trimmed(&call.arguments, "flow_id"), &call.context, true).await?;

    Ok(object(json!({
        "flow": {
            "id": flow.id,
            "name": flow.name,
            "description": flow.description,
            "readme": flow.readme,
            "source_type": flow.source_type,
            "flow_type": flow.flow_type,
            "manual_input": flow.manual_input,
            "default_inputs": flow.default_inputs,
            "is_published": flow.is_published,
            "available_in_mcp": flow.available_in_mcp,
            "visibility": flow.visibility,
            "team_id": flow.team_id,
            "folder_id": flow.folder_id,
            "workspace_folder_id": flow.workspace_folder_id,
            "owner_id": flow.owner_id,
            "settings": {
                "queue_index": flow.queue_index,
                "proxy_mode": flow.proxy_mode,
                "workspace_proxy_id": flow.workspace_proxy_id,
                "timeout_seconds": flow.timeout_seconds,
                "operator_seconds": flow.operator_seconds,
                "max_retries": flow.max_retries,
                "include_raw_output": flow.include_raw_output,
                "include_input_in_output": flow.include_input_in_output,
                "include_context_in_output": flow.include_context_in_output,
                "always_success_response": flow.always_success_response,
                "export_artifacts_screenshots": flow.export_artifacts_screenshots,
                "export_artifacts_downloads": flow.export_artifacts_downloads,
                "export_artifacts_recording": flow.export_artifacts_recording,
                "finally_enabled": flow.finally_enabled,
            },
            "created_at": iso8601(flow.created_at.as_ref()),
            "updated_at": iso8601(flow.updated_at.as_ref()),
        },
    })))
}

async fn source(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let flow = flow_for_source_access(&call.arguments, &call.context).await?;

    Ok(object(json!({
        "flow": {
            "id": flow.id,
            "flow_type": flow.flow_type,
            "code": flow.code,
            "nodal_graph": flow.nodal_graph,
            "content_updated_at": date(flow.content_updated_at.or(flow.updated_at).as_ref()),
        },
    })))
}

async fn versions(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let flow = flow_for_source_access(&call.arguments, &call.context).await?;
    let published_version = published_version_number(flow.published_version_id).await?;
    let versions: Vec<Value> = FlowVersion::query()
        .filter(FlowVersion::flow_id.eq(&flow.id))
        .with(FlowVersion::publisher)
        .order_by(FlowVersion::version.desc())
        .get()
        .await?
        .iter()
        .map(|version| Value::Object(version_metadata(version)))
        .collect();

    Ok(object(json!({
        "flow_id": flow.id,
        "published_version": published_version,
        "versions": versions,
    })))
}

async fn version(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let flow = flow_for_source_access(&call.arguments, &call.context).await?;
    let number = version_number(&call.arguments)?;
    let mut version = find_version(&flow.id, number)
        .await?
        .ok_or_else(|| invalid("version", "Flow version not found."))?;
    version.load(FlowVersion::publisher).await?;

    let mut payload = version_metadata(&version);
    payload.insert("code".to_owned(), json!(version.code));
    payload.insert("nodal_graph".to_owned(), json!(version.nodal_graph));

    Ok(object(json!({ "version": payload })))
}

async fn restore_version(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let flow_id = trimmed(&arguments, "flow_id");
    let number = version_number(&arguments)?;
    let client_timestamp = trimmed(&arguments, "content_updated_at");
    required_identifiers(&flow_id, &client_timestamp, "flow_id", "Flow ID is required.")?;

    let (flow, restored) = db::transaction_with_attempts(3, async |_| {
        let mut flow = locked_editable_flow(&context, &flow_id).await?;
        if flow.source_type != "code" {
            return Err(invalid(
                "flow_id",
                "Library and repository flows cannot be restored. Duplicate the flow first.",
            ));
        }
        let version = find_version(&flow.id, number)
            .await?
            .ok_or_else(|| invalid("version", "Flow version not found."))?;
        ensure_current(
            &client_timestamp,
            flow.content_updated_at.or(flow.updated_at),
            "This flow changed since it was read. Read the latest source and retry.",
        )?;

        let nodal_graph = if version.flow_type == "nodal" {
            json!(version.nodal_graph)
        } else {
            Value::Null
        };
        let changes = Map::from_iter([
            ("code".to_owned(), json!(version.code)),
            ("nodal_graph".to_owned(), nodal_graph),
            ("flow_type".to_owned(), json!(version.flow_type)),
        ]);
        persistence::update(&mut flow, &changes).await?;

        Ok((flow, version))
    })
    .await?;
    let flow = flow.fresh().await?.unwrap_or(flow);

    Ok(object(json!({
        "flow": {
            "id": flow.id,
            "restored_version": restored.version,
            "flow_type": flow.flow_type,
            "is_published": flow.is_published,
            "published_version": published_version_number(flow.published_version_id).await?,
            "content_updated_at": date(flow.content_updated_at.or(flow.updated_at).as_ref()),
        },
    })))
}

async fn folders(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let folders = visible_folders(&trimmed(&call.arguments, "search"), &call.context).await?;

    Ok(object(json!({ "folders": folders })))
}

async fn creation_options(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let folders = visible_folders("", &call.context).await?;

    Ok(object(json!({
        "visibility_scopes": feature_flags::allowed_scopes("owner").await?,
        "teams": member_teams(&call.context).await?,
        "folders": folders,
        "defaults": { "visibility": "owner", "is_published": false, "available_in_mcp": true },
    })))
}

async fn catalog(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let mode = if arguments::string(arguments, "mode", "") == "code" {
        "code"
    } else {
        "flow"
    };
    let query = trimmed(arguments, "query").to_ascii_lowercase();
    let entries: Vec<&Value> = nodal_catalog::entries(mode)?
        .iter()
        .filter(|entry| query.is_empty() || php_json(entry).to_ascii_lowercase().contains(&query))
        .collect();
    let total = entries.len();
    let limit = arguments::integer(arguments, "limit", if query.is_empty() { 20 } else { 5 }).clamp(1, 20) as usize;
    let cursor = trimmed(arguments, "cursor");
    let offset = if !cursor.is_empty() && cursor.bytes().all(|byte| byte.is_ascii_digit()) {
        cursor.parse::<usize>().unwrap_or(usize::MAX)
    } else {
        0
    };
    let page: Vec<Value> = entries
        .iter()
        .skip(offset)
        .take(limit)
        .map(|entry| {
            if query.is_empty() {
                compact_entry(entry)
            } else {
                (*entry).clone()
            }
        })
        .collect();
    let next_offset = offset.saturating_add(page.len());

    Ok(object(json!({
        "mode": if mode == "code" { "code" } else { "nodal" },
        "nodes": page,
        "total": total,
        "next_cursor": (next_offset < total).then(|| next_offset.to_string()),
    })))
}

fn compact_entry(entry: &Value) -> Value {
    let mut compact = Map::new();
    for key in ["name", "signature", "description", "category", "aliases"] {
        let Some(value) = entry.get(key) else {
            continue;
        };
        let empty = match value {
            Value::Null => true,
            Value::String(text) => text.is_empty(),
            Value::Array(items) => items.is_empty(),
            Value::Object(fields) => fields.is_empty(),
            _ => false,
        };
        if !empty {
            compact.insert(key.to_owned(), value.clone());
        }
    }

    Value::Object(compact)
}

async fn flow_resources(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let flow_id = trimmed(&arguments, "flow_id");
    let flow = if flow_id.is_empty() {
        None
    } else {
        Some(resolver::flow(&flow_id, &context, false).await?)
    };
    if let Some(flow) = &flow
        && !flow.available_in_mcp
        && !context.user.can(FlowPolicy::update, flow).await?
    {
        return Err(invalid("flow_id", "Flow is not available in MCP."));
    }
    let kinds: Vec<String> = match arguments.get("kinds") {
        Some(Value::Array(requested)) => KINDS
            .iter()
            .filter(|kind| requested.iter().any(|item| item.as_str() == Some(**kind)))
            .map(|kind| (*kind).to_owned())
            .collect(),
        _ => KINDS.iter().map(|kind| (*kind).to_owned()).collect(),
    };
    let limit = arguments::integer(&arguments, "limit", 100).clamp(1, 100);

    let resources = authoring_projection::project(
        &context.workspace,
        &context.user,
        ResourceQuery {
            flow: flow.as_ref(),
            kinds: Some(kinds),
            search: Some(trimmed(&arguments, "query")),
            limit: Some(limit as u64),
            ..ResourceQuery::default()
        },
    )
    .await?;
    let resources = if resources.is_empty() {
        Value::Array(Vec::new())
    } else {
        Value::Object(
            resources
                .into_iter()
                .map(|(kind, items)| (kind.to_owned(), Value::Array(items)))
                .collect(),
        )
    };

    Ok(object(json!({ "resources": resources })))
}

async fn update_settings(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let flow = resolver::flow(&trimmed(&arguments, "flow_id"), &context, true).await?;
    let mut settings = arguments.clone();
    settings.shift_remove("flow_id");
    let flow = settings_update::update(&flow, &context.user, &settings).await?;

    Ok(object(json!({
        "flow": {
            "id": flow.id,
            "name": flow.name,
            "settings": {
                "queue_index": flow.queue_index,
                "proxy_mode": flow.proxy_mode,
                "workspace_proxy_id": flow.workspace_proxy_id,
                "finally_enabled": flow.finally_enabled,
            },
        },
    })))
}

async fn write_flow(call: McpToolCall, flow_type: &'static str) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let mut attributes = arguments.clone();
    for key in ["folder_id", "workspace_folder_id", "team_id", "flow_type"] {
        attributes.shift_remove(key);
    }
    if flow_type == "nodal" {
        attributes.shift_remove("code");
    }

    let team_id = trimmed(&arguments, "team_id");
    if !team_id.is_empty() {
        attributes.insert("team_id".to_owned(), json!(resolver::team(&team_id, &context).await?));
    } else if arguments.get("team_id") == Some(&Value::Null) {
        attributes.insert("team_id".to_owned(), Value::Null);
    }
    for field in ["folder_id", "workspace_folder_id"] {
        let folder_id = trimmed(&arguments, field);
        if !folder_id.is_empty() {
            attributes.insert(
                field.to_owned(),
                json!(resolve_folder_id(&folder_id, &context, field).await?),
            );
        } else if arguments.get(field) == Some(&Value::Null) {
            attributes.insert(field.to_owned(), Value::Null);
        }
    }

    let written = write::write(&attributes, flow_type, &context.user, &context.workspace).await?;
    let flow = written.flow;

    Ok(object(json!({
        "flow": {
            "operation": written.operation.as_str(),
            "id": flow.id,
            "name": flow.name,
            "flow_type": flow.flow_type,
            "visibility": flow.visibility,
            "is_published": flow.is_published,
            "published_version": published_version_number(flow.published_version_id).await?,
            "available_in_mcp": flow.available_in_mcp,
            "queue_index": flow.queue_index,
            "finally_enabled": flow.finally_enabled,
            "content_updated_at": date(flow.content_updated_at.as_ref()),
            "url": format!("{}#code", laravel::url::to(&format!("/flows/{}", flow.id))),
        },
    })))
}

async fn set_publication(call: McpToolCall, publish: bool) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let flow_id = trimmed(&arguments, "flow_id");
    let client_timestamp = trimmed(&arguments, "content_updated_at");
    required_identifiers(&flow_id, &client_timestamp, "flow_id", "Flow ID is required.")?;

    let flow = db::transaction_with_attempts(3, async |_| {
        let mut flow = locked_editable_flow(&context, &flow_id).await?;
        if is_library_locked(&flow) {
            return Err(invalid(
                "flow_id",
                "Library flows cannot be published. Duplicate the flow first.",
            ));
        }
        ensure_current(
            &client_timestamp,
            flow.content_updated_at.or(flow.updated_at),
            "This flow changed since it was read. Read the latest source and retry.",
        )?;

        if !publish {
            flow.update().is_published(false).await?;

            return Ok(flow);
        }

        validate_publishable(&flow)?;
        let latest: Option<i32> = FlowVersion::query()
            .filter(FlowVersion::flow_id.eq(&flow.id))
            .max(FlowVersion::version)
            .await?;
        let version = create!(FlowVersion {
            flow_id: &flow.id,
            version: latest.map_or(1, |latest| latest + 1),
            code: flow.code.clone(),
            nodal_graph: if flow.flow_type == "nodal" {
                flow.nodal_graph.as_ref().cloned()
            } else {
                None
            },
            flow_type: &flow.flow_type,
            published_by: context.user.id.clone(),
            published_at: laravel::now(),
        })
        .await?;
        flow.update()
            .published_version_id(version.id)
            .is_published(true)
            .await?;

        Ok(flow)
    })
    .await?;

    Ok(object(json!({
        "flow": {
            "id": flow.id,
            "name": flow.name,
            "is_published": flow.is_published,
            "published_version": published_version_number(flow.published_version_id).await?,
            "content_updated_at": date(flow.content_updated_at.as_ref()),
        },
    })))
}

fn validate_publishable(flow: &Flow) -> laravel::Result<()> {
    let content = Map::from_iter([
        ("code".to_owned(), json!(flow.code)),
        ("nodal_graph".to_owned(), json!(flow.nodal_graph)),
    ]);
    let mut fields = vec![Field::string("code").required()];
    let mut extra = Vec::new();
    if flow.flow_type == "nodal" {
        fields.push(Field::array("nodal_graph").required());
        if let Some(graph) = flow
            .nodal_graph
            .as_ref()
            .filter(|graph| graph.is_object() || graph.is_array())
            && let Err(message) = validate_nodal_graph(graph, NodalGraphContext::Flow, false, nodal_catalog_entries()?)
        {
            extra.push(("nodal_graph".to_owned(), message));
        }
    }
    attributes::validate_with(&content, &fields, extra)?;

    Ok(())
}

async fn locked_editable_flow(context: &McpToolContext, flow_id: &str) -> laravel::Result<Flow> {
    let flow = Flow::query()
        .filter(Flow::workspace_id.eq(&context.workspace.id))
        .filter(Flow::id.eq(flow_id))
        .lock_for_update()
        .first()
        .await?;
    match flow {
        Some(flow) if context.user.can(FlowPolicy::update, &flow).await? => Ok(flow),
        _ => Err(invalid("flow_id", "Flow not found or not editable.")),
    }
}

async fn flow_for_source_access(arguments: &McpArguments, context: &McpToolContext) -> laravel::Result<Flow> {
    let flow = resolver::flow(&trimmed(arguments, "flow_id"), context, false).await?;
    if !flow.available_in_mcp && !context.user.can(FlowPolicy::update, &flow).await? {
        return Err(invalid("flow_id", "Flow is not available in MCP."));
    }

    Ok(flow)
}

async fn find_version(flow_id: &str, number: i64) -> laravel::Result<Option<FlowVersion>> {
    let Ok(number) = i32::try_from(number) else {
        return Ok(None);
    };

    FlowVersion::query()
        .filter(FlowVersion::flow_id.eq(flow_id))
        .filter(FlowVersion::version.eq(number))
        .first()
        .await
}

fn version_number(arguments: &McpArguments) -> laravel::Result<i64> {
    let version = arguments::integer(arguments, "version", 0);
    if version < 1 {
        return Err(invalid("version", "A positive flow version is required."));
    }

    Ok(version)
}

fn version_metadata(version: &FlowVersion) -> Map<String, Value> {
    let publisher = version.publisher.try_loaded().and_then(Option::as_ref).map_or(
        Value::Null,
        |publisher| json!({ "id": publisher.id, "name": publisher.name }),
    );

    object(json!({
        "id": version.id,
        "version": version.version,
        "flow_type": version.flow_type,
        "published_at": date(Some(&version.published_at)),
        "publisher": publisher,
    }))
}

async fn published_version_number(published_version_id: Option<i64>) -> laravel::Result<Option<i32>> {
    let Some(id) = published_version_id else {
        return Ok(None);
    };

    Ok(FlowVersion::find(id).await?.map(|version| version.version))
}

async fn visible_folders(search: &str, context: &McpToolContext) -> laravel::Result<Vec<Value>> {
    let workspace_id = &context.workspace.id;
    let mut query = Folder::query()
        .filter(Folder::workspace_id.eq(workspace_id))
        .filter(visibility::folders_for_user(&context.user, Some(workspace_id)).await?);
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!("folders.name like {pattern}"));
    }

    Ok(query
        .order_by(Folder::name.asc())
        .get()
        .await?
        .iter()
        .map(|folder| {
            json!({
                "id": folder.id,
                "name": folder.name,
                "parent_id": folder.parent_id,
                "is_shared": folder.is_shared,
                "team_id": folder.team_id,
                "owner_id": folder.owner_id,
            })
        })
        .collect())
}

async fn resolve_folder_id(id: &str, context: &McpToolContext, field: &str) -> laravel::Result<String> {
    let workspace_id = &context.workspace.id;
    let folder = Folder::query()
        .filter(Folder::workspace_id.eq(workspace_id))
        .filter(Folder::id.eq(id))
        .filter(visibility::folders_for_user(&context.user, Some(workspace_id)).await?)
        .first()
        .await?;

    folder
        .map(|folder| folder.id)
        .ok_or_else(|| invalid(field, "The selected folder is invalid."))
}

/// The teams the user belongs to in the workspace, with their membership pivot.
pub(super) async fn member_teams(context: &McpToolContext) -> laravel::Result<Vec<Value>> {
    type Row = (
        String,
        String,
        String,
        String,
        String,
        Option<Timestamp>,
        Option<Timestamp>,
    );

    let rows: Vec<Row> = db::table("workspace_teams")
        .join("team_user", col("workspace_teams.id").eq(col("team_user.team_id")))
        .select([
            "workspace_teams.id",
            "workspace_teams.name",
            "team_user.user_id",
            "team_user.team_id",
            "team_user.workspace_id",
            "team_user.created_at",
            "team_user.updated_at",
        ])
        .filter(col("team_user.user_id").eq(context.user.id.as_str()))
        .filter(col("workspace_teams.workspace_id").eq(context.workspace.id.as_str()))
        .order_by("workspace_teams.name")
        .get()
        .await?;

    Ok(rows
        .into_iter()
        .map(|(id, name, user_id, team_id, workspace_id, created_at, updated_at)| {
            json!({
                "id": id,
                "name": name,
                "pivot": {
                    "user_id": user_id,
                    "team_id": team_id,
                    "workspace_id": workspace_id,
                    "created_at": date(created_at.as_ref()),
                    "updated_at": date(updated_at.as_ref()),
                },
            })
        })
        .collect())
}

/// Fails unless both the resource ID and the client's content timestamp were given.
pub(super) fn required_identifiers(
    identifier: &str,
    client_timestamp: &str,
    field: &str,
    message: &str,
) -> laravel::Result<()> {
    if identifier.is_empty() {
        return Err(invalid(field, message));
    }
    if client_timestamp.is_empty() {
        return Err(invalid("content_updated_at", "The content timestamp is required."));
    }

    Ok(())
}

/// Fails unless the client read the content the server still holds.
pub(super) fn ensure_current(
    client_timestamp: &str,
    server_timestamp: Option<Timestamp>,
    changed: &str,
) -> laravel::Result<()> {
    let Some(client) = persistence::timestamp(&Value::String(client_timestamp.to_owned())) else {
        return Err(invalid("content_updated_at", "The content timestamp is invalid."));
    };
    if server_timestamp != Some(client) {
        return Err(invalid("content_updated_at", changed));
    }

    Ok(())
}

pub(super) fn trimmed(arguments: &McpArguments, key: &str) -> String {
    coerce::trim(&arguments::string(arguments, key, "")).to_owned()
}

pub(super) fn iso8601(value: Option<&Timestamp>) -> Value {
    value.map_or(Value::Null, |value| {
        Value::String(value.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string())
    })
}

pub(super) fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}
