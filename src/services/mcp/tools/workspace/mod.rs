pub(super) mod input;
pub(super) mod resource;

use laravel::auth::Authorizable;
use laravel::db::{self, col};
use serde_json::{Map, Value, json};

use self::input::{Rule, check};
use self::resource::{iso8601, object};
use super::{McpToolCall, McpToolOutput, McpTools};
use crate::dto::workspace::WorkspaceMutationData;
use crate::models::{Flow, User, Workspace};
use crate::proprietary::policies::WorkspacePolicy;
use crate::proprietary::services::feature_flags;
use crate::services::workspace::limits::Limits;
use crate::services::workspace::provisioner;
use crate::support::browser_language;

const UPDATABLE: [&str; 21] = [
    "name",
    "lookup_key",
    "runs_retention_default",
    "runs_retention_max",
    "default_flow_timeout_seconds",
    "max_flow_timeout_seconds",
    "max_retries_default",
    "max_retries_max",
    "viewport_width",
    "viewport_height",
    "keyboard_speed",
    "default_user_agent",
    "default_language",
    "click_markers_enabled",
    "icon_type",
    "icon_value",
    "icon_color",
    "allow_trigger_advertising",
    "flow_run_access_follows_visibility",
    "require_two_factor",
    "default_flow_code",
];

/// Registers the workspace tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    tools.add(
        "get_current_workspace",
        "Get the workspace connected to this MCP endpoint.",
        json!({ "type": "object", "properties": {} }),
        current,
    );
    tools.add(
        "update_current_workspace",
        "Update settings for the workspace connected to this MCP endpoint.",
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "maxLength": 255 },
                "lookup_key": { "type": ["string", "null"], "maxLength": 255 },
                "runs_retention_default": { "type": "integer", "minimum": 0, "maximum": 100000 },
                "runs_retention_max": { "type": "integer", "minimum": 0, "maximum": 100000 },
                "default_flow_timeout_seconds": { "type": "integer", "minimum": 0, "maximum": 9999999 },
                "max_flow_timeout_seconds": { "type": "integer", "minimum": 0, "maximum": 9999999 },
                "max_retries_default": { "type": "integer", "minimum": 0, "maximum": 255 },
                "max_retries_max": { "type": "integer", "minimum": 0, "maximum": 255 },
                "viewport_width": { "type": "integer", "minimum": 320, "maximum": 3840 },
                "viewport_height": { "type": "integer", "minimum": 200, "maximum": 2160 },
                "keyboard_speed": { "type": "integer", "minimum": 0, "maximum": 10000 },
                "default_user_agent": { "type": ["string", "null"], "maxLength": 512, "description": "Default browser user agent for flows in this workspace. Null inherits the instance default." },
                "default_language": { "type": ["string", "null"], "maxLength": browser_language::MAX_LENGTH, "description": "Default browser language for flows in this workspace, as comma-separated BCP 47 tags (for example \"fr-FR,fr\"). Sets Accept-Language and navigator.language; websites may still pick a language from the IP address. Null inherits the instance default." },
                "click_markers_enabled": { "type": "boolean", "description": "Draw a ripple where automated clicks land, in run replays and the live view. Flows can override it." },
                "icon_type": { "type": "string", "enum": ["emoji", "color"] },
                "icon_value": { "type": ["string", "null"] },
                "icon_color": { "type": ["string", "null"] },
                "allow_trigger_advertising": { "type": "boolean" },
                "flow_run_access_follows_visibility": {
                    "type": "boolean",
                    "description": "Allow anyone who can view a flow to view all of its runs.",
                },
                "require_two_factor": {
                    "type": "boolean",
                    "description": "Require 2FA for all workspace members. Requires the two-factor enforcement entitlement.",
                },
                "default_flow_code": { "type": ["string", "null"] },
            },
        }),
        update,
    );

    Ok(())
}

async fn current(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    Ok(object(
        json!({ "workspace": serialize(&call.context.workspace).await? }),
    ))
}

async fn update(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let McpToolCall { arguments, context, .. } = call;
    let workspace = &context.workspace;
    context.user.authorize(WorkspacePolicy::update, workspace).await?;

    let lookup_key = Rule::Unique {
        table: "workspaces",
        column: "lookup_key",
        workspace_id: None,
        ignore_id: Some(&workspace.id),
    };
    let integer = |min, max| [Rule::Sometimes, Rule::Integer, Rule::Min(min), Rule::Max(max)];
    check(&arguments, "name", &[Rule::Sometimes, Rule::String, Rule::Max(255)]).await?;
    check(
        &arguments,
        "lookup_key",
        &[
            Rule::Sometimes,
            Rule::Nullable,
            Rule::String,
            Rule::Max(255),
            Rule::Regex(r"\A[a-z][a-z0-9_-]*\n?\z"),
            lookup_key,
        ],
    )
    .await?;
    check(&arguments, "runs_retention_default", &integer(0, 100_000)).await?;
    check(&arguments, "runs_retention_max", &integer(0, 100_000)).await?;
    check(&arguments, "default_flow_timeout_seconds", &integer(0, 9_999_999)).await?;
    check(&arguments, "max_flow_timeout_seconds", &integer(0, 9_999_999)).await?;
    check(&arguments, "max_retries_default", &integer(0, 255)).await?;
    check(&arguments, "max_retries_max", &integer(0, 255)).await?;
    check(&arguments, "viewport_width", &integer(320, 3840)).await?;
    check(&arguments, "viewport_height", &integer(200, 2160)).await?;
    check(&arguments, "keyboard_speed", &integer(0, 10_000)).await?;
    check(
        &arguments,
        "default_user_agent",
        &[
            Rule::Sometimes,
            Rule::Nullable,
            Rule::String,
            Rule::Max(512),
            Rule::Regex(r"\A[\x20-\x7E]+\n?\z"),
        ],
    )
    .await?;
    check(
        &arguments,
        "default_language",
        &[
            Rule::Sometimes,
            Rule::Nullable,
            Rule::String,
            Rule::Max(browser_language::MAX_LENGTH as i64),
            Rule::Regex(browser_language::PATTERN),
        ],
    )
    .await?;
    check(&arguments, "click_markers_enabled", &[Rule::Sometimes, Rule::Boolean]).await?;
    check(
        &arguments,
        "icon_type",
        &[Rule::Sometimes, Rule::In(&["emoji", "color"])],
    )
    .await?;
    check(
        &arguments,
        "icon_value",
        &[Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(&arguments, "icon_color", &[Rule::Nullable, Rule::String, Rule::Max(7)]).await?;
    check(
        &arguments,
        "allow_trigger_advertising",
        &[Rule::Sometimes, Rule::Boolean],
    )
    .await?;
    check(
        &arguments,
        "flow_run_access_follows_visibility",
        &[Rule::Sometimes, Rule::Boolean],
    )
    .await?;
    check(&arguments, "require_two_factor", &[Rule::Sometimes, Rule::Boolean]).await?;
    check(
        &arguments,
        "default_flow_code",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(65_000)],
    )
    .await?;

    let validated: Map<String, Value> = UPDATABLE
        .iter()
        .filter_map(|field| Some(((*field).to_owned(), arguments.get(*field)?.clone())))
        .collect();
    let data = WorkspaceMutationData::from_validated(&validated)
        .map_err(|error| laravel::Error::msg(error.to_string()))?
        .normalized(workspace, &Limits::current().await?, true)?;
    let workspace = provisioner::update(workspace, &data).await?;

    Ok(object(json!({ "workspace": serialize(&workspace).await? })))
}

async fn serialize(workspace: &Workspace) -> laravel::Result<Value> {
    let owner_id = User::query()
        .filter(User::id.eq(&workspace.owner_id))
        .exists()
        .await?
        .then(|| workspace.owner_id.clone());
    let flows_count = Flow::query()
        .filter(Flow::workspace_id.eq(&workspace.id))
        .count()
        .await?;
    let users_count = db::table("users")
        .join("user_workspace", col("users.id").eq(col("user_workspace.user_id")))
        .filter(col("user_workspace.workspace_id").eq(workspace.id.as_str()))
        .count()
        .await?;
    let require_two_factor =
        feature_flags::enabled("two_factor_enforcement_enabled").await? && workspace.require_two_factor;

    Ok(json!({
        "id": workspace.id,
        "name": workspace.name,
        "slug": workspace.slug,
        "lookup_key": workspace.lookup_key,
        "owner_id": owner_id,
        "preferences": {
            "runs_retention_default": workspace.runs_retention_default,
            "runs_retention_max": workspace.runs_retention_max,
            "default_flow_timeout_seconds": workspace.default_flow_timeout_seconds,
            "max_flow_timeout_seconds": workspace.max_flow_timeout_seconds,
            "max_retries_default": workspace.max_retries_default,
            "max_retries_max": workspace.max_retries_max,
            "viewport_width": workspace.viewport_width,
            "viewport_height": workspace.viewport_height,
            "keyboard_speed": workspace.keyboard_speed,
            "default_user_agent": workspace.default_user_agent,
            "default_language": workspace.default_language,
            "click_markers_enabled": workspace.click_markers_enabled,
            "allow_trigger_advertising": workspace.allow_trigger_advertising,
            "flow_run_access_follows_visibility": workspace.flow_run_access_follows_visibility,
            "require_two_factor": require_two_factor,
            "default_flow_code": workspace.default_flow_code,
        },
        "appearance": {
            "icon_type": workspace.icon_type,
            "icon_value": workspace.icon_value,
            "icon_color": workspace.icon_color,
            "icon_url": workspace.icon_url()?,
        },
        "flows_count": flows_count,
        "users_count": users_count,
        "created_at": iso8601(workspace.created_at.as_ref()),
        "updated_at": iso8601(workspace.updated_at.as_ref()),
    }))
}
