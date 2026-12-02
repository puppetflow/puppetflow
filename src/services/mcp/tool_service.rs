use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::tools::{self, McpArguments, McpToolCall, McpToolContext, McpToolOutput, McpTools, invalid};
use crate::models::{User, Workspace, WorkspaceMcpSetting};

/// Each tool's title and whether it only reads.
const TOOL_METADATA: [(&str, &str, bool); 71] = [
    ("search_flows", "Search Flows", true),
    ("get_flow_details", "Get Flow Details", true),
    ("get_flow_source", "Get Flow Source", true),
    ("list_flow_versions", "List Flow Versions", true),
    ("get_flow_version", "Get Flow Version", true),
    ("restore_flow_version", "Restore Flow Version", false),
    ("list_folders", "List Folders", true),
    ("get_flow_creation_options", "Get Flow Creation Options", true),
    ("get_nodal_catalog", "Get Nodal Catalog", true),
    ("list_flow_resources", "List Flow Resources", true),
    ("update_flow_settings", "Update Flow Settings", false),
    ("write_code_flow", "Write Code Flow", false),
    ("write_nodal_flow", "Write Nodal Flow", false),
    ("publish_flow", "Publish Flow", false),
    ("unpublish_flow", "Unpublish Flow", false),
    ("search_data_tables", "Search Data Tables", true),
    ("get_data_table", "Get Data Table", true),
    ("get_data_table_rows", "Get Data Table Rows", true),
    ("update_data_table", "Update Data Table", false),
    ("search_mailboxes", "Search Mailboxes", true),
    ("get_mailbox", "Get Mailbox", true),
    ("update_mailbox", "Update Mailbox", false),
    ("search_notification_channels", "Search Notification Channels", true),
    ("get_notification_channel", "Get Notification Channel", true),
    ("update_notification_channel", "Update Notification Channel", false),
    ("search_media_assets", "Search Media Assets", true),
    ("get_media_asset", "Get Media Asset", true),
    ("search_media_folders", "Search Media Folders", true),
    ("get_media_folder", "Get Media Folder", true),
    ("upload_media_asset", "Upload Media Asset", false),
    ("update_media_asset", "Update Media Asset", false),
    ("update_media_folder", "Update Media Folder", false),
    ("search_ai_models", "Search AI Models", true),
    ("get_ai_model", "Get AI Model", true),
    ("update_ai_model", "Update AI Model", false),
    ("list_flow_triggers", "List Flow Triggers", true),
    ("create_flow_trigger", "Create Flow Trigger", false),
    ("update_flow_trigger", "Update Flow Trigger", false),
    ("delete_flow_trigger", "Delete Flow Trigger", false),
    ("list_flow_actions", "List Flow Actions", true),
    ("create_flow_action", "Create Flow Action", false),
    ("update_flow_action", "Update Flow Action", false),
    ("delete_flow_action", "Delete Flow Action", false),
    ("search_snippets", "Search Snippets", true),
    ("get_snippet_source", "Get Snippet Source", true),
    ("get_snippet_creation_options", "Get Snippet Creation Options", true),
    ("write_code_snippet", "Write Code Snippet", false),
    ("write_nodal_snippet", "Write Nodal Snippet", false),
    ("publish_snippet", "Publish Snippet", false),
    ("unpublish_snippet", "Unpublish Snippet", false),
    ("search_runs", "Search Runs", true),
    ("list_flow_runs", "List Flow Runs", true),
    ("run_flow", "Run Flow", false),
    ("get_run", "Get Run", true),
    ("get_run_result", "Get Run Result", true),
    ("continue_human_validation", "Continue Human Validation", false),
    ("list_artifacts", "List Artifacts", true),
    ("get_latest_screenshot", "Get Latest Screenshot", true),
    ("download_artifact", "Download Artifact", true),
    ("get_recording", "Get Recording", true),
    ("get_recording_lastshot", "Get Last Recording Frame", true),
    ("get_current_workspace", "Get Current Workspace", true),
    ("update_current_workspace", "Update Current Workspace", false),
    ("list_workspace_members", "List Workspace Members", true),
    ("list_teams", "List Teams", true),
    ("get_team", "Get Team", true),
    ("create_team", "Create Team", false),
    ("update_team", "Update Team", false),
    ("add_team_members", "Add Team Members", false),
    ("replace_team_members", "Replace Team Members", false),
    ("set_member_teams", "Set Member Teams", false),
];

const DESTRUCTIVE_TOOLS: [&str; 15] = [
    "write_code_flow",
    "write_nodal_flow",
    "restore_flow_version",
    "create_flow_trigger",
    "update_flow_trigger",
    "delete_flow_trigger",
    "create_flow_action",
    "update_flow_action",
    "delete_flow_action",
    "write_code_snippet",
    "write_nodal_snippet",
    "run_flow",
    "continue_human_validation",
    "replace_team_members",
    "set_member_teams",
];

const OPEN_WORLD_TOOLS: [&str; 6] = [
    "create_flow_trigger",
    "update_flow_trigger",
    "create_flow_action",
    "update_flow_action",
    "run_flow",
    "continue_human_validation",
];

/// The fields of each tool's structured result and their type: `array`, `object`, `boolean`,
/// `integer`, `string`, `nullable-integer`, `nullable-string` or `mixed`.
const OUTPUT_FIELDS: [(&str, &[(&str, &str)]); 71] = [
    ("search_flows", &[("flows", "array")]),
    ("get_flow_details", &[("flow", "object")]),
    ("get_flow_source", &[("flow", "object")]),
    (
        "list_flow_versions",
        &[
            ("flow_id", "string"),
            ("published_version", "nullable-integer"),
            ("versions", "array"),
        ],
    ),
    ("get_flow_version", &[("version", "object")]),
    ("restore_flow_version", &[("flow", "object")]),
    ("list_folders", &[("folders", "array")]),
    (
        "get_flow_creation_options",
        &[
            ("visibility_scopes", "array"),
            ("teams", "array"),
            ("folders", "array"),
            ("defaults", "object"),
        ],
    ),
    (
        "get_nodal_catalog",
        &[
            ("mode", "string"),
            ("nodes", "array"),
            ("total", "integer"),
            ("next_cursor", "nullable-string"),
        ],
    ),
    ("list_flow_resources", &[("resources", "object")]),
    ("update_flow_settings", &[("flow", "object")]),
    ("write_code_flow", &[("flow", "object")]),
    ("write_nodal_flow", &[("flow", "object")]),
    ("publish_flow", &[("flow", "object")]),
    ("unpublish_flow", &[("flow", "object")]),
    ("search_data_tables", &[("data_tables", "array")]),
    ("get_data_table", &[("data_table", "object")]),
    (
        "get_data_table_rows",
        &[
            ("data_table_id", "string"),
            ("rows", "array"),
            ("limit", "integer"),
            ("offset", "integer"),
            ("has_more", "boolean"),
        ],
    ),
    ("update_data_table", &[("data_table", "object")]),
    ("search_mailboxes", &[("mailboxes", "array")]),
    ("get_mailbox", &[("mailbox", "object")]),
    ("update_mailbox", &[("mailbox", "object")]),
    ("search_notification_channels", &[("notification_channels", "array")]),
    ("get_notification_channel", &[("notification_channel", "object")]),
    ("update_notification_channel", &[("notification_channel", "object")]),
    (
        "search_media_assets",
        &[
            ("media_assets", "array"),
            ("limit", "integer"),
            ("offset", "integer"),
            ("has_more", "boolean"),
        ],
    ),
    ("get_media_asset", &[("media_asset", "object")]),
    ("search_media_folders", &[("media_folders", "array")]),
    ("get_media_folder", &[("media_folder", "object")]),
    ("upload_media_asset", &[("media_asset", "object")]),
    ("update_media_asset", &[("media_asset", "object")]),
    ("update_media_folder", &[("media_folder", "object")]),
    ("search_ai_models", &[("ai_models", "array")]),
    ("get_ai_model", &[("ai_model", "object")]),
    ("update_ai_model", &[("ai_model", "object")]),
    ("list_flow_triggers", &[("triggers", "array")]),
    ("create_flow_trigger", &[("trigger", "object")]),
    ("update_flow_trigger", &[("trigger", "object")]),
    (
        "delete_flow_trigger",
        &[("deleted", "boolean"), ("trigger_id", "string")],
    ),
    ("list_flow_actions", &[("actions", "array")]),
    ("create_flow_action", &[("action", "object")]),
    ("update_flow_action", &[("action", "object")]),
    ("delete_flow_action", &[("deleted", "boolean"), ("action_id", "string")]),
    ("search_snippets", &[("snippets", "array")]),
    ("get_snippet_source", &[("snippet", "object")]),
    (
        "get_snippet_creation_options",
        &[
            ("visibility_scopes", "array"),
            ("teams", "array"),
            ("defaults", "object"),
        ],
    ),
    ("write_code_snippet", &[("snippet", "object")]),
    ("write_nodal_snippet", &[("snippet", "object")]),
    ("publish_snippet", &[("snippet", "object")]),
    ("unpublish_snippet", &[("snippet", "object")]),
    ("search_runs", &[("runs", "array")]),
    ("list_flow_runs", &[("runs", "array")]),
    (
        "run_flow",
        &[("run_id", "integer"), ("flow_id", "string"), ("status", "string")],
    ),
    ("get_run", &[("run", "object")]),
    (
        "get_run_result",
        &[
            ("run_id", "integer"),
            ("status", "string"),
            ("output", "mixed"),
            ("error_message", "nullable-string"),
            ("duration_ms", "nullable-integer"),
        ],
    ),
    (
        "continue_human_validation",
        &[
            ("run_id", "integer"),
            ("status", "string"),
            ("continue_requested", "boolean"),
        ],
    ),
    ("list_artifacts", &[("artifacts", "array")]),
    (
        "get_latest_screenshot",
        &[("run_id", "integer"), ("screenshot", "mixed")],
    ),
    (
        "download_artifact",
        &[("artifact", "object"), ("authorization", "string")],
    ),
    (
        "get_recording",
        &[("run_id", "integer"), ("url", "string"), ("authorization", "string")],
    ),
    (
        "get_recording_lastshot",
        &[("run_id", "integer"), ("url", "string"), ("authorization", "string")],
    ),
    ("get_current_workspace", &[("workspace", "object")]),
    ("update_current_workspace", &[("workspace", "object")]),
    ("list_workspace_members", &[("members", "array")]),
    ("list_teams", &[("teams", "array")]),
    ("get_team", &[("team", "object")]),
    ("create_team", &[("team", "object")]),
    ("update_team", &[("team", "object")]),
    ("add_team_members", &[("team", "object")]),
    ("replace_team_members", &[("team", "object")]),
    (
        "set_member_teams",
        &[("user_id", "string"), ("workspace_id", "string"), ("team_ids", "array")],
    ),
];

const ALWAYS_AVAILABLE_TOOLS: [&str; 1] = ["get_nodal_catalog"];

const HUMAN_DESCRIPTIONS: [(&str, &str); 47] = [
    (
        "get_flow_details",
        "Read the details and Flow Inputs of a flow exposed to MCP.",
    ),
    (
        "list_flow_versions",
        "List the published snapshots available for a flow.",
    ),
    (
        "get_flow_version",
        "Read the exact source stored in a published flow version.",
    ),
    (
        "restore_flow_version",
        "Restore a published version into the editable flow draft.",
    ),
    (
        "run_flow",
        "Run a flow exposed to MCP, optionally overriding its Flow Inputs.",
    ),
    (
        "get_nodal_catalog",
        "Browse the nodes and capabilities available when building visual flows.",
    ),
    (
        "list_flow_resources",
        "List the workspace resources that can be referenced by a flow or snippet.",
    ),
    (
        "update_flow_settings",
        "Update FINALLY, queue, and proxy settings without replacing flow content.",
    ),
    ("write_code_flow", "Create or update a flow written in JavaScript."),
    (
        "write_nodal_flow",
        "Create or update a visual flow built from connected nodes.",
    ),
    ("publish_flow", "Publish the current flow draft as a new version."),
    (
        "unpublish_flow",
        "Unpublish a flow while keeping its draft and version history.",
    ),
    (
        "search_data_tables",
        "Find Data Tables and inspect their groups, schemas, and capabilities.",
    ),
    (
        "get_data_table",
        "Read Data Table metadata, schema, capabilities, and row count.",
    ),
    (
        "get_data_table_rows",
        "Read filtered and paginated Data Table rows directly.",
    ),
    (
        "update_data_table",
        "Rename or organize a Data Table without changing its rows.",
    ),
    (
        "search_mailboxes",
        "Find visible mailboxes with counts, groups, and scope metadata.",
    ),
    (
        "get_mailbox",
        "Read mailbox metadata, flow watchers, and matching rules.",
    ),
    (
        "update_mailbox",
        "Update a mailbox description or group without changing its address.",
    ),
    (
        "search_notification_channels",
        "Find notification channels without exposing provider secrets.",
    ),
    (
        "get_notification_channel",
        "Read safe notification channel and integration metadata.",
    ),
    (
        "update_notification_channel",
        "Rename, organize, enable, or disable a notification channel.",
    ),
    (
        "search_media_assets",
        "Find Media Library assets without downloading their content.",
    ),
    (
        "get_media_asset",
        "Read Media Library asset metadata and authenticated route paths.",
    ),
    (
        "search_media_folders",
        "Find Media Library folders with relationships and item counts.",
    ),
    (
        "get_media_folder",
        "Read Media Library folder metadata, scope, and permissions.",
    ),
    ("upload_media_asset", "Upload a Media Library file from base64 content."),
    (
        "update_media_asset",
        "Update Media Library asset metadata without replacing the file.",
    ),
    (
        "update_media_folder",
        "Rename or reorder a Media Library folder without moving it.",
    ),
    (
        "search_ai_models",
        "Find AI Models by name, capability, group, or scope.",
    ),
    (
        "get_ai_model",
        "Read AI Model provider, capabilities, and safe integration metadata.",
    ),
    ("update_ai_model", "Rename, organize, enable, or disable an AI Model."),
    (
        "list_flow_triggers",
        "List the cron and webhook triggers configured for a flow.",
    ),
    (
        "create_flow_trigger",
        "Create a cron schedule or webhook trigger for a flow.",
    ),
    ("update_flow_trigger", "Update a cron schedule or webhook trigger."),
    ("delete_flow_trigger", "Permanently delete a flow trigger."),
    (
        "list_flow_actions",
        "List the post-run webhook actions configured for a flow.",
    ),
    ("create_flow_action", "Create a post-run webhook action for a flow."),
    ("update_flow_action", "Update a post-run webhook action."),
    ("delete_flow_action", "Permanently delete a post-run webhook action."),
    (
        "search_snippets",
        "Find published snippets available in this workspace.",
    ),
    ("get_snippet_source", "Read the editable source of a snippet."),
    (
        "get_snippet_creation_options",
        "List the scopes and teams available when creating a snippet.",
    ),
    ("write_code_snippet", "Create or update a reusable JavaScript snippet."),
    ("write_nodal_snippet", "Create or update a reusable visual snippet."),
    ("publish_snippet", "Publish the current snippet draft as a new version."),
    (
        "unpublish_snippet",
        "Unpublish a snippet while keeping its draft and version history.",
    ),
];

/// The aliases older clients and settings use for tools that were split or renamed.
const TOOL_ALIASES: [&str; 2] = ["create_flow", "execute_flow"];

/// The tools of the registry with their title, output schema and annotations, as `tools/list`
/// returns them. Discovery stays the same for every workspace so clients may cache it; workspace
/// settings are enforced on each call.
pub async fn list_tools() -> laravel::Result<Vec<Value>> {
    Ok(definitions(&tools::all().await?)?)
}

/// Runs a tool for the user in the workspace. A disabled or unknown tool, and invalid arguments,
/// fail with an `InvalidInput` error.
pub async fn call(name: &str, arguments: McpArguments, context: McpToolContext) -> laravel::Result<McpToolOutput> {
    let registry = tools::all().await?;
    let name = normalize_called_tool_name(name, &arguments);
    let enabled = enabled_tool_names_in(&registry, &context.setting)?;
    if !enabled.iter().any(|tool| *tool == name) {
        return Err(invalid("name", "MCP tool is disabled for this workspace."));
    }
    assert_embedded_publication_allowed(name, &arguments, &enabled)?;

    let Some(tool) = registry.find(name) else {
        return Err(invalid("name", "Unknown MCP tool."));
    };

    tool.call(McpToolCall {
        name: name.to_owned(),
        arguments,
        context: Arc::new(context),
    })
    .await
}

/// [`call`] with a context built from the request's credential.
pub async fn call_as(
    name: &str,
    arguments: McpArguments,
    user: &User,
    workspace: &Workspace,
    setting: &WorkspaceMcpSetting,
    artifact_route_name: &'static str,
    server_path: &str,
) -> laravel::Result<McpToolOutput> {
    call(
        name,
        arguments,
        McpToolContext {
            user: user.clone(),
            workspace: workspace.clone(),
            setting: setting.clone(),
            artifact_route_name,
            server_path: server_path.to_owned(),
        },
    )
    .await
}

pub async fn all_tools() -> laravel::Result<Vec<Value>> {
    list_tools().await
}

pub async fn all_tool_names() -> laravel::Result<Vec<String>> {
    Ok(listed_names(&tools::all().await?).map(str::to_owned).collect())
}

pub fn human_description(name: &str, fallback: &str) -> String {
    HUMAN_DESCRIPTIONS
        .iter()
        .find(|(tool, _)| *tool == name)
        .map_or(fallback, |(_, description)| description)
        .to_owned()
}

pub async fn default_tool_names() -> laravel::Result<Vec<String>> {
    all_tool_names().await
}

/// The names `enabled_tools` settings may contain, aliases included.
pub async fn accepted_tool_names() -> laravel::Result<Vec<String>> {
    let registry = tools::all().await?;
    let mut names: Vec<String> = known_names(&registry).into_iter().map(str::to_owned).collect();
    names.extend(TOOL_ALIASES.iter().map(|alias| (*alias).to_owned()));

    Ok(names)
}

/// Known tool names from a submitted list, with the aliases expanded, in order and without duplicates.
pub async fn normalize_tool_names(names: &[Value]) -> laravel::Result<Vec<String>> {
    let registry = tools::all().await?;

    Ok(normalize_in(&registry, names).into_iter().map(str::to_owned).collect())
}

/// The tools a workspace turned on, plus the tools that are always available.
pub async fn configured_tool_names(setting: &WorkspaceMcpSetting) -> laravel::Result<Vec<String>> {
    let registry = tools::all().await?;

    Ok(configured_in(&registry, setting)
        .into_iter()
        .map(str::to_owned)
        .collect())
}

/// The tools a workspace may call: the configured tools and the read tools they depend on.
pub async fn enabled_tool_names(setting: &WorkspaceMcpSetting) -> laravel::Result<Vec<String>> {
    let registry = tools::all().await?;

    Ok(enabled_tool_names_in(&registry, setting)?
        .into_iter()
        .map(str::to_owned)
        .collect())
}

fn definitions(registry: &McpTools) -> laravel::Result<Vec<Value>> {
    let mut tools = Vec::new();
    for definition in registry.definitions() {
        let name = definition.get("name").and_then(Value::as_str).unwrap_or_default();
        let Some((_, title, read_only)) = TOOL_METADATA.iter().find(|(tool, _, _)| *tool == name) else {
            return Err(laravel::Error::msg(format!(
                "MCP tool {name} is missing directory metadata."
            )));
        };

        let mut tool: Map<String, Value> = definition.clone();
        tool.insert("title".to_owned(), json!(title));
        tool.insert("outputSchema".to_owned(), output_schema(name)?);
        tool.insert(
            "annotations".to_owned(),
            json!({
                "title": title,
                "readOnlyHint": read_only,
                "destructiveHint": DESTRUCTIVE_TOOLS.contains(&name),
                "openWorldHint": OPEN_WORLD_TOOLS.contains(&name),
            }),
        );
        tools.push(Value::Object(tool));
    }

    let unused: Vec<&str> = TOOL_METADATA
        .iter()
        .map(|(name, _, _)| *name)
        .filter(|name| !listed_names(registry).any(|listed| listed == *name))
        .collect();
    if !unused.is_empty() {
        tracing::warn!("MCP directory metadata references unknown tools: {}", unused.join(", "));
    }

    Ok(tools)
}

fn output_schema(name: &str) -> laravel::Result<Value> {
    let Some((_, fields)) = OUTPUT_FIELDS.iter().find(|(tool, _)| *tool == name) else {
        return Err(laravel::Error::msg(format!(
            "MCP tool {name} is missing an output schema."
        )));
    };

    let mut properties = Map::new();
    for (field, kind) in *fields {
        let schema = match *kind {
            "array" => json!({ "type": "array", "items": {} }),
            "object" => json!({ "type": "object" }),
            "boolean" => json!({ "type": "boolean" }),
            "integer" => json!({ "type": "integer" }),
            "nullable-integer" => json!({ "type": ["integer", "null"] }),
            "nullable-string" => json!({ "type": ["string", "null"] }),
            "string" => json!({ "type": "string" }),
            _ => json!({}),
        };
        properties.insert((*field).to_owned(), schema);
    }

    Ok(json!({
        "type": "object",
        "additionalProperties": false,
        "required": fields.iter().map(|(field, _)| *field).collect::<Vec<_>>(),
        "properties": properties,
    }))
}

fn listed_names(registry: &McpTools) -> impl Iterator<Item = &str> {
    registry
        .definitions()
        .filter_map(|definition| definition.get("name").and_then(Value::as_str))
}

fn known_names(registry: &McpTools) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for name in registry.handled_names() {
        if !names.contains(&name) {
            names.push(name);
        }
    }

    names
}

fn normalize_in(registry: &McpTools, names: &[Value]) -> Vec<&'static str> {
    let mut normalized: Vec<&str> = Vec::new();
    for name in names.iter().filter_map(Value::as_str) {
        match name {
            "create_flow" => normalized.extend(["write_code_flow", "write_nodal_flow"]),
            "execute_flow" => normalized.push("run_flow"),
            name => normalized.push(name),
        }
    }

    unique_known(normalized, &known_names(registry))
}

fn configured_in(registry: &McpTools, setting: &WorkspaceMcpSetting) -> Vec<&'static str> {
    let known = known_names(registry);
    let mut configured: Vec<&str> = match setting.enabled_tools.as_ref() {
        Some(Value::Array(names)) => normalize_in(registry, names),
        Some(Value::Object(names)) => normalize_in(registry, &names.values().cloned().collect::<Vec<_>>()),
        _ => listed_names(registry).collect(),
    };
    configured.extend(ALWAYS_AVAILABLE_TOOLS);

    unique_known(configured, &known)
}

fn enabled_tool_names_in(registry: &McpTools, setting: &WorkspaceMcpSetting) -> laravel::Result<Vec<&'static str>> {
    let mut effective: Vec<&str> = configured_in(registry, setting);
    let has_any = |effective: &[&str], names: &[&str]| names.iter().any(|name| effective.contains(name));

    if has_any(
        &effective,
        &[
            "update_flow_settings",
            "write_code_flow",
            "write_nodal_flow",
            "publish_flow",
            "unpublish_flow",
        ],
    ) {
        effective.extend([
            "search_flows",
            "get_flow_details",
            "get_flow_source",
            "get_flow_creation_options",
            "list_flow_resources",
        ]);
    }
    if effective.contains(&"restore_flow_version") {
        effective.extend([
            "search_flows",
            "get_flow_details",
            "get_flow_source",
            "list_flow_versions",
            "get_flow_version",
        ]);
    }
    if has_any(
        &effective,
        &[
            "write_code_snippet",
            "write_nodal_snippet",
            "publish_snippet",
            "unpublish_snippet",
        ],
    ) {
        effective.extend([
            "search_snippets",
            "get_snippet_source",
            "get_snippet_creation_options",
            "list_flow_resources",
        ]);
    }
    if effective.contains(&"update_mailbox") {
        effective.extend(["search_mailboxes", "get_mailbox"]);
    }
    if effective.contains(&"update_notification_channel") {
        effective.extend(["search_notification_channels", "get_notification_channel"]);
    }
    if effective.contains(&"update_media_asset") || effective.contains(&"upload_media_asset") {
        effective.extend(["search_media_assets", "get_media_asset", "search_media_folders"]);
    }
    if effective.contains(&"update_media_folder") {
        effective.extend(["search_media_folders", "get_media_folder"]);
    }
    if effective.contains(&"update_ai_model") {
        effective.extend(["search_ai_models", "get_ai_model"]);
    }

    let listed: Vec<&'static str> = registry
        .handled_names()
        .filter(|name| listed_names(registry).any(|listed| listed == *name))
        .collect();

    Ok(unique_known(effective, &listed))
}

/// The names that are known, in their first order, without duplicates.
fn unique_known(names: Vec<&str>, known: &[&'static str]) -> Vec<&'static str> {
    let mut unique: Vec<&'static str> = Vec::new();
    for name in names {
        if let Some(known) = known.iter().find(|known| **known == name)
            && !unique.contains(known)
        {
            unique.push(known);
        }
    }

    unique
}

fn normalize_called_tool_name<'a>(name: &'a str, arguments: &McpArguments) -> &'a str {
    match name {
        "execute_flow" => "run_flow",
        "create_flow" if arguments.get("flow_type").and_then(Value::as_str) == Some("code") => "write_code_flow",
        "create_flow" => "write_nodal_flow",
        name => name,
    }
}

fn assert_embedded_publication_allowed(name: &str, arguments: &McpArguments, enabled: &[&str]) -> laravel::Result<()> {
    let mut required = None;
    if name == "write_code_flow" || name == "write_nodal_flow" {
        match arguments.get("is_published") {
            Some(Value::Bool(true)) => required = Some(("publish_flow", "is_published")),
            Some(Value::Bool(false))
                if arguments
                    .get("flow_id")
                    .and_then(Value::as_str)
                    .is_some_and(|flow_id| !flow_id.trim().is_empty()) =>
            {
                required = Some(("unpublish_flow", "is_published"));
            }
            _ => {}
        }
    } else if (name == "write_code_snippet" || name == "write_nodal_snippet")
        && arguments.get("publish") == Some(&Value::Bool(true))
    {
        required = Some(("publish_snippet", "publish"));
    }

    match required {
        Some((tool, field)) if !enabled.contains(&tool) => Err(invalid(
            field,
            &format!("The {tool} MCP tool is disabled for this workspace."),
        )),
        _ => Ok(()),
    }
}
