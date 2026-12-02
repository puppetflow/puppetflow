// Explicit proprietary scope: shared trigger and action scopes in this module implement paid Puppetflow
// features and are licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

mod validation;

use std::future::Future;

use laravel::auth::Authorizable;
use laravel::db::{self, col};
use serde_json::{Map, Value, json};

use self::validation::{Rule, boolean, check, lookup, validated};
use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid, resolver};
use crate::models::{Flow, FlowAction, FlowTrigger};
use crate::policies::Ability;
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::{FlowActionPolicy, FlowPolicy, FlowTriggerPolicy};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::licensing::iso8601;
use crate::support::json_column::{self, JsonText};
use crate::support::{coerce, cron, ids};

const FORBIDDEN_WEBHOOK_HEADERS: [&str; 5] = [
    "connection",
    "content-length",
    "host",
    "proxy-authorization",
    "transfer-encoding",
];

const TRIGGER_FIELDS: [&str; 8] = [
    "type",
    "label",
    "group",
    "input_template",
    "config",
    "is_active",
    "scope",
    "team_id",
];

const ACTION_FIELDS: [&str; 10] = [
    "label",
    "group",
    "config",
    "is_active",
    "fire_on_error",
    "export_artifacts_screenshots",
    "export_artifacts_downloads",
    "export_artifacts_recording",
    "scope",
    "team_id",
];

/// Registers the flow trigger and action tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let flow_id = json!({ "type": "string", "description": "MCP-enabled flow ID." });
    let trigger_id = json!({ "type": "string", "pattern": "^trig_[A-Za-z0-9]{12}$" });
    let action_id = json!({ "type": "string", "pattern": "^act_[A-Za-z0-9]{12}$" });
    let scope = json!({ "type": "string", "enum": ["owner", "workspace", "team"], "default": "owner" });
    let team_id = json!({ "type": ["string", "null"], "pattern": "^team_[A-Za-z0-9]{12}$" });
    let trigger_config = json!({
        "type": "object",
        "additionalProperties": false,
        "description": "For cron, provide cron_expression such as \"0 5 * * *\". For webhook, merge_post_data defaults to true.",
        "properties": {
            "cron_expression": { "type": "string" },
            "merge_post_data": { "type": "boolean" },
        },
    });
    let action_config = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "url": { "type": "string", "format": "uri", "description": "HTTP or HTTPS webhook destination." },
            "secret": { "type": ["string", "null"], "description": "Optional HMAC-SHA256 signing secret." },
            "headers": {
                "type": ["array", "null"],
                "maxItems": 20,
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["key", "value"],
                    "properties": {
                        "key": { "type": "string" },
                        "value": { "type": "string" },
                    },
                },
            },
        },
    });
    let mut required_action_config = action_config.clone();
    if let Value::Object(config) = &mut required_action_config {
        config.insert("required".to_owned(), json!(["url"]));
    }

    tools.add(
        "list_flow_triggers",
        "List cron and webhook triggers visible to the connected user for an MCP-enabled flow. Webhook tokens and endpoint URLs are never returned.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id"],
            "properties": {
                "flow_id": flow_id,
                "type": { "type": "string", "enum": ["webhook", "cron"] },
                "is_active": { "type": "boolean" },
            },
        }),
        list_triggers,
    );
    tools.add(
        "create_flow_trigger",
        "Create a cron or webhook trigger for an MCP-enabled flow. For requests such as \"run every day at 5 AM\", create a cron trigger with cron_expression \"0 5 * * *\". Cron schedules use the trigger owner's timezone. input_template contains Flow Input values supplied whenever this trigger starts the flow.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id", "type", "label"],
            "properties": {
                "flow_id": flow_id,
                "type": { "type": "string", "enum": ["webhook", "cron"] },
                "label": { "type": "string", "maxLength": 255 },
                "group": { "type": ["string", "null"], "maxLength": 100 },
                "input_template": { "type": ["object", "null"], "additionalProperties": true },
                "config": trigger_config,
                "is_active": { "type": "boolean", "default": true },
                "scope": scope,
                "team_id": team_id,
            },
        }),
        create_trigger,
    );
    tools.add(
        "update_flow_trigger",
        "Update a cron or webhook trigger. The trigger type and owner cannot be changed. Omitted fields keep their current values.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["trigger_id"],
            "properties": {
                "trigger_id": trigger_id,
                "label": { "type": "string", "maxLength": 255 },
                "group": { "type": ["string", "null"], "maxLength": 100 },
                "input_template": { "type": ["object", "null"], "additionalProperties": true },
                "config": trigger_config,
                "is_active": { "type": "boolean" },
                "scope": scope,
                "team_id": team_id,
            },
        }),
        update_trigger,
    );
    tools.add(
        "delete_flow_trigger",
        "Permanently delete a flow trigger.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["trigger_id"],
            "properties": { "trigger_id": trigger_id },
        }),
        delete_trigger,
    );
    tools.add(
        "list_flow_actions",
        "List post-run webhook actions visible to the connected user for an MCP-enabled flow. Webhook URLs, signing secrets, and header values are never returned.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id"],
            "properties": {
                "flow_id": flow_id,
                "is_active": { "type": "boolean" },
                "fire_on_error": { "type": "boolean" },
            },
        }),
        list_actions,
    );
    tools.add(
        "create_flow_action",
        "Create a post-run webhook action for an MCP-enabled flow. The webhook receives flow and run identifiers, status, output, and error details. Optional signing secrets and header values are accepted but never returned.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["flow_id", "label", "config"],
            "properties": {
                "flow_id": flow_id,
                "label": { "type": "string", "maxLength": 255 },
                "group": { "type": ["string", "null"], "maxLength": 100 },
                "config": required_action_config,
                "is_active": { "type": "boolean", "default": true },
                "fire_on_error": { "type": "boolean", "default": false },
                "export_artifacts_screenshots": { "type": ["boolean", "null"] },
                "export_artifacts_downloads": { "type": ["boolean", "null"] },
                "export_artifacts_recording": { "type": ["boolean", "null"] },
                "scope": scope,
                "team_id": team_id,
            },
        }),
        create_action,
    );
    tools.add(
        "update_flow_action",
        "Update a post-run webhook action. Omitted fields and omitted config keys keep their current values. Set secret to null or headers to an empty array to clear them. Sensitive configuration is never returned.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["action_id"],
            "properties": {
                "action_id": action_id,
                "label": { "type": "string", "maxLength": 255 },
                "group": { "type": ["string", "null"], "maxLength": 100 },
                "config": action_config,
                "is_active": { "type": "boolean" },
                "fire_on_error": { "type": "boolean" },
                "export_artifacts_screenshots": { "type": ["boolean", "null"] },
                "export_artifacts_downloads": { "type": ["boolean", "null"] },
                "export_artifacts_recording": { "type": ["boolean", "null"] },
                "scope": scope,
                "team_id": team_id,
            },
        }),
        update_action,
    );
    tools.add(
        "delete_flow_action",
        "Permanently delete a post-run webhook action.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["action_id"],
            "properties": { "action_id": action_id },
        }),
        delete_action,
    );

    Ok(())
}

async fn list_triggers(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let types = trigger_types();
    check(arguments, "flow_id", "flow id", &[Rule::Required, Rule::String]).await?;
    check(arguments, "type", "type", &[Rule::Sometimes, Rule::In(&types)]).await?;
    check(arguments, "is_active", "is active", &[Rule::Sometimes, Rule::Boolean]).await?;

    let identifier = arguments.get("flow_id").and_then(Value::as_str).unwrap_or_default();
    let flow = resolver::flow(identifier, context, true).await?;
    let mut query = FlowTrigger::query()
        .filter(FlowTrigger::flow_id.eq(&flow.id))
        .with(FlowTrigger::flow);
    if let Some(kind) = arguments.get("type") {
        query = query.filter(FlowTrigger::kind.eq(coerce::scalar_string(kind).unwrap_or_default()));
    }
    if let Some(is_active) = arguments.get("is_active") {
        query = query.filter(FlowTrigger::is_active.eq(boolean(is_active)));
    }

    let mut triggers = Vec::new();
    for trigger in query.latest(FlowTrigger::created_at).get().await? {
        if context.user.can(FlowTriggerPolicy::view, &trigger).await? {
            triggers.push(serialize_trigger(&trigger));
        }
    }

    Ok(output("triggers", Value::Array(triggers)))
}

async fn create_trigger(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let identifier = arguments::string(arguments, "flow_id", "");
    let flow = resolver::flow(coerce::trim(&identifier), context, true).await?;
    authorize_flow_update(&flow, context).await?;
    let data = validate_trigger(arguments, None).await?;
    let scope = data.get("scope").and_then(Value::as_str).unwrap_or("owner").to_owned();
    let team_id = if scope == "team" {
        string_field(&data, "team_id")
    } else {
        None
    };
    assignment::ensure_owner_satisfies_scope(&context.workspace.id, &context.user.id, &scope, team_id.as_deref())
        .await?;

    let kind = string_field(&data, "type").unwrap_or_default();
    let token = (kind == "webhook").then(|| laravel::str::random(48));
    let mut create = FlowTrigger::create()
        .id(ids::generate(FlowTrigger::ID_PREFIX))
        .flow_id(flow.id.clone())
        .user_id(context.user.id.clone())
        .kind(kind)
        .label(string_field(&data, "label").unwrap_or_default())
        .config(data.get("config").cloned())
        .scope(scope)
        .team_id(team_id)
        .token(token);
    if data.contains_key("group") {
        create = create.group(string_field(&data, "group"));
    }
    if let Some(input_template) = data.get("input_template") {
        create = create.input_template(stored_array(input_template));
    }
    let is_active = data.get("is_active").map(boolean);
    if let Some(is_active) = is_active {
        create = create.is_active(is_active);
    }
    let trigger = create.await?;

    // The created model only holds the attributes that were set, so an omitted is_active reads as false.
    let mut serialized = serialize_trigger(&trigger);
    serialized["is_active"] = json!(is_active.unwrap_or(false));

    Ok(output("trigger", serialized))
}

async fn update_trigger(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let mut trigger = find_trigger(arguments, context, Ability::Update).await?;
    let mut data = validate_trigger(arguments, Some(&trigger.kind)).await?;
    apply_scope(
        &mut data,
        Ownership {
            scope: &trigger.scope,
            team_id: trigger.team_id.as_deref(),
            owner_id: &trigger.user_id,
        },
        context.user.can(FlowTriggerPolicy::manage_scope, &trigger),
        &context.workspace.id,
    )
    .await?;

    json_column::update(&mut trigger, |trigger| {
        if data.contains_key("label") {
            trigger.label = string_field(&data, "label").unwrap_or_default();
        }
        if data.contains_key("group") {
            trigger.group = string_field(&data, "group");
        }
        if let Some(input_template) = data.get("input_template") {
            trigger.input_template = JsonText(stored_array(input_template));
        }
        if let Some(config) = data.get("config") {
            trigger.config = JsonText(Some(config.clone()));
        }
        if let Some(is_active) = data.get("is_active") {
            trigger.is_active = boolean(is_active);
        }
        if let Some(scope) = string_field(&data, "scope") {
            trigger.scope = scope;
        }
        if data.contains_key("team_id") {
            trigger.team_id = string_field(&data, "team_id");
        }
    })
    .await?;

    Ok(output("trigger", serialize_trigger(&trigger)))
}

async fn delete_trigger(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let trigger = find_trigger(&call.arguments, &call.context, Ability::Delete).await?;
    let id = trigger.id.clone();
    trigger.delete().await?;

    let mut output = McpToolOutput::new();
    output.insert("deleted".to_owned(), json!(true));
    output.insert("trigger_id".to_owned(), json!(id));

    Ok(output)
}

async fn list_actions(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    check(arguments, "flow_id", "flow id", &[Rule::Required, Rule::String]).await?;
    check(arguments, "is_active", "is active", &[Rule::Sometimes, Rule::Boolean]).await?;
    check(
        arguments,
        "fire_on_error",
        "fire on error",
        &[Rule::Sometimes, Rule::Boolean],
    )
    .await?;

    let identifier = arguments.get("flow_id").and_then(Value::as_str).unwrap_or_default();
    let flow = resolver::flow(identifier, context, true).await?;
    let mut query = FlowAction::query()
        .filter(FlowAction::flow_id.eq(&flow.id))
        .with(FlowAction::flow);
    if let Some(is_active) = arguments.get("is_active") {
        query = query.filter(FlowAction::is_active.eq(boolean(is_active)));
    }
    if let Some(fire_on_error) = arguments.get("fire_on_error") {
        query = query.filter(FlowAction::fire_on_error.eq(boolean(fire_on_error)));
    }

    let mut actions = Vec::new();
    for action in query.latest(FlowAction::created_at).get().await? {
        if context.user.can(FlowActionPolicy::view, &action).await? {
            actions.push(serialize_action(&action));
        }
    }

    Ok(output("actions", Value::Array(actions)))
}

async fn create_action(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let identifier = arguments::string(arguments, "flow_id", "");
    let flow = resolver::flow(coerce::trim(&identifier), context, true).await?;
    authorize_flow_update(&flow, context).await?;
    let data = validate_action(arguments, true).await?;
    let scope = data.get("scope").and_then(Value::as_str).unwrap_or("owner").to_owned();
    let team_id = if scope == "team" {
        string_field(&data, "team_id")
    } else {
        None
    };
    assignment::ensure_owner_satisfies_scope(&context.workspace.id, &context.user.id, &scope, team_id.as_deref())
        .await?;

    let mut create = FlowAction::create()
        .id(ids::generate(FlowAction::ID_PREFIX))
        .flow_id(flow.id.clone())
        .user_id(context.user.id.clone())
        .kind("webhook".to_owned())
        .label(string_field(&data, "label").unwrap_or_default())
        .config(data.get("config").and_then(stored_array))
        .scope(scope)
        .team_id(team_id);
    if data.contains_key("group") {
        create = create.group(string_field(&data, "group"));
    }
    let is_active = data.get("is_active").map(boolean);
    if let Some(is_active) = is_active {
        create = create.is_active(is_active);
    }
    let fire_on_error = data.get("fire_on_error").map(boolean);
    if let Some(fire_on_error) = fire_on_error {
        create = create.fire_on_error(fire_on_error);
    }
    if let Some(value) = data.get("export_artifacts_screenshots") {
        create = create.export_artifacts_screenshots(nullable_boolean(value));
    }
    if let Some(value) = data.get("export_artifacts_downloads") {
        create = create.export_artifacts_downloads(nullable_boolean(value));
    }
    if let Some(value) = data.get("export_artifacts_recording") {
        create = create.export_artifacts_recording(nullable_boolean(value));
    }
    let action = create.await?;

    // The created model only holds the attributes that were set, so omitted flags read as false.
    let mut serialized = serialize_action(&action);
    serialized["is_active"] = json!(is_active.unwrap_or(false));
    serialized["fire_on_error"] = json!(fire_on_error.unwrap_or(false));

    Ok(output("action", serialized))
}

async fn update_action(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let arguments = &call.arguments;
    let context = &call.context;
    let mut action = find_action(arguments, context, Ability::Update).await?;
    let mut data = validate_action(arguments, false).await?;
    if let Some(incoming) = data.get("config") {
        let mut config = Map::new();
        if let Some(current) = action.config.as_deref().filter(|current| coerce::is_array(current)) {
            config.extend(
                coerce::array_entries(current)
                    .into_iter()
                    .map(|(key, value)| (key, value.clone())),
            );
        }
        if coerce::is_array(incoming) {
            config.extend(
                coerce::array_entries(incoming)
                    .into_iter()
                    .map(|(key, value)| (key, value.clone())),
            );
        }
        data.insert("config".to_owned(), Value::Object(config));
    }
    apply_scope(
        &mut data,
        Ownership {
            scope: &action.scope,
            team_id: action.team_id.as_deref(),
            owner_id: &action.user_id,
        },
        context.user.can(FlowActionPolicy::manage_scope, &action),
        &context.workspace.id,
    )
    .await?;

    let mut update = action.update();
    if data.contains_key("label") {
        update = update.label(string_field(&data, "label").unwrap_or_default());
    }
    if data.contains_key("group") {
        update = update.group(string_field(&data, "group"));
    }
    if let Some(config) = data.get("config") {
        update = update.config(stored_array(config));
    }
    if let Some(is_active) = data.get("is_active") {
        update = update.is_active(boolean(is_active));
    }
    if let Some(fire_on_error) = data.get("fire_on_error") {
        update = update.fire_on_error(boolean(fire_on_error));
    }
    if let Some(value) = data.get("export_artifacts_screenshots") {
        update = update.export_artifacts_screenshots(nullable_boolean(value));
    }
    if let Some(value) = data.get("export_artifacts_downloads") {
        update = update.export_artifacts_downloads(nullable_boolean(value));
    }
    if let Some(value) = data.get("export_artifacts_recording") {
        update = update.export_artifacts_recording(nullable_boolean(value));
    }
    if let Some(scope) = string_field(&data, "scope") {
        update = update.scope(scope);
    }
    if data.contains_key("team_id") {
        update = update.team_id(string_field(&data, "team_id"));
    }
    update.await?;

    Ok(output("action", serialize_action(&action)))
}

async fn delete_action(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    let action = find_action(&call.arguments, &call.context, Ability::Delete).await?;
    let id = action.id.clone();
    action.delete().await?;

    let mut output = McpToolOutput::new();
    output.insert("deleted".to_owned(), json!(true));
    output.insert("action_id".to_owned(), json!(id));

    Ok(output)
}

/// The validated trigger fields, with `config` reduced to the keys of the trigger's type.
/// `existing_type` is the type of the trigger being updated, `None` when creating one.
async fn validate_trigger(
    arguments: &Map<String, Value>,
    existing_type: Option<&str>,
) -> laravel::Result<Map<String, Value>> {
    let creating = existing_type.is_none();
    let types = trigger_types();
    let scopes = feature_flags::allowed_scopes("owner").await?;
    let presence = || if creating { Rule::Required } else { Rule::Sometimes };
    let type_presence = if creating { Rule::Required } else { Rule::Prohibited };
    check(arguments, "type", "type", &[type_presence, Rule::In(&types)]).await?;
    check(arguments, "label", "label", &[presence(), Rule::String, Rule::Max(255)]).await?;
    check(
        arguments,
        "group",
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(
        arguments,
        "input_template",
        "input template",
        &[Rule::Sometimes, Rule::Nullable, Rule::Array],
    )
    .await?;
    check(arguments, "config", "config", &[Rule::Sometimes, Rule::Array]).await?;
    check(arguments, "is_active", "is active", &[Rule::Sometimes, Rule::Boolean]).await?;
    check(arguments, "scope", "scope", &[Rule::Sometimes, Rule::In(&scopes)]).await?;
    check(
        arguments,
        "team_id",
        "team id",
        &[Rule::Sometimes, Rule::Nullable, Rule::String],
    )
    .await?;

    let mut data = validated(arguments, &TRIGGER_FIELDS);
    if !creating {
        data.shift_remove("type");
    }
    let kind = existing_type.map_or_else(|| string_field(&data, "type").unwrap_or_default(), str::to_owned);
    if kind == "cron" && (creating || data.contains_key("config")) {
        let expression = data
            .get("config")
            .filter(|config| coerce::is_array(config))
            .and_then(|config| coerce::array_get(config, "cron_expression"))
            .and_then(Value::as_str)
            .filter(|expression| cron::is_valid_expression(expression))
            .map(str::to_owned);
        let Some(expression) = expression else {
            return Err(invalid(
                "config.cron_expression",
                "A valid cron expression is required.",
            ));
        };
        data.insert("config".to_owned(), json!({ "cron_expression": expression }));
    } else if let Some(config) = data.get("config") {
        let merge_post_data = coerce::get(config, "merge_post_data")
            .cloned()
            .unwrap_or(Value::Bool(true));
        let Value::Bool(merge_post_data) = merge_post_data else {
            return Err(invalid(
                "config.merge_post_data",
                "The merge_post_data value must be boolean.",
            ));
        };
        data.insert("config".to_owned(), json!({ "merge_post_data": merge_post_data }));
    } else if creating {
        data.insert("config".to_owned(), json!({ "merge_post_data": true }));
    }

    Ok(data)
}

async fn validate_action(arguments: &Map<String, Value>, creating: bool) -> laravel::Result<Map<String, Value>> {
    let scopes = feature_flags::allowed_scopes("owner").await?;
    let presence = || if creating { Rule::Required } else { Rule::Sometimes };
    check(arguments, "label", "label", &[presence(), Rule::String, Rule::Max(255)]).await?;
    check(
        arguments,
        "group",
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(
        arguments,
        "config",
        "config",
        &[presence(), Rule::ArrayKeys(&["url", "secret", "headers"])],
    )
    .await?;
    check(
        arguments,
        "config.url",
        "config.url",
        &[presence(), Rule::String, Rule::Max(2048), Rule::Url],
    )
    .await?;
    check(
        arguments,
        "config.secret",
        "config.secret",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(4096)],
    )
    .await?;
    check(
        arguments,
        "config.headers",
        "config.headers",
        &[Rule::Sometimes, Rule::Nullable, Rule::Array, Rule::Max(20)],
    )
    .await?;
    let header_keys: Vec<String> = lookup(arguments, "config.headers")
        .filter(|headers| coerce::is_array(headers))
        .map(|headers| coerce::array_entries(headers).into_iter().map(|(key, _)| key).collect())
        .unwrap_or_default();
    for key in &header_keys {
        let path = format!("config.headers.{key}");
        check(arguments, &path, &path, &[Rule::ArrayKeys(&["key", "value"])]).await?;
    }
    for key in &header_keys {
        let path = format!("config.headers.{key}.key");
        let rules = [
            Rule::Required,
            Rule::String,
            Rule::Max(100),
            Rule::NotMatching(|text| text.contains(['\r', '\n', ':'])),
        ];
        check(arguments, &path, &path, &rules).await?;
    }
    for key in &header_keys {
        let path = format!("config.headers.{key}.value");
        let rules = [
            Rule::Required,
            Rule::String,
            Rule::Max(4096),
            Rule::NotMatching(|text| text.contains(['\r', '\n'])),
        ];
        check(arguments, &path, &path, &rules).await?;
    }
    check(arguments, "is_active", "is active", &[Rule::Sometimes, Rule::Boolean]).await?;
    check(
        arguments,
        "fire_on_error",
        "fire on error",
        &[Rule::Sometimes, Rule::Boolean],
    )
    .await?;
    for (field, attribute) in [
        ("export_artifacts_screenshots", "export artifacts screenshots"),
        ("export_artifacts_downloads", "export artifacts downloads"),
        ("export_artifacts_recording", "export artifacts recording"),
    ] {
        check(
            arguments,
            field,
            attribute,
            &[Rule::Sometimes, Rule::Nullable, Rule::Boolean],
        )
        .await?;
    }
    check(arguments, "scope", "scope", &[Rule::Sometimes, Rule::In(&scopes)]).await?;
    check(
        arguments,
        "team_id",
        "team id",
        &[Rule::Sometimes, Rule::Nullable, Rule::String],
    )
    .await?;

    let data = validated(arguments, &ACTION_FIELDS);
    if let Some(headers) = data.get("config").and_then(|config| coerce::get(config, "headers")) {
        for (index, header) in coerce::array_entries(headers) {
            let key = coerce::get_str(header, "key").unwrap_or_default().to_ascii_lowercase();
            if FORBIDDEN_WEBHOOK_HEADERS.contains(&key.as_str()) {
                return Err(invalid(
                    &format!("config.headers.{index}.key"),
                    "This HTTP header cannot be overridden.",
                ));
            }
        }
    }

    Ok(data)
}

async fn authorize_flow_update(flow: &Flow, context: &McpToolContext) -> laravel::Result<()> {
    if !context.user.can(FlowPolicy::update, flow).await? {
        return Err(invalid("flow_id", "Flow not found or forbidden."));
    }

    Ok(())
}

async fn find_trigger(
    arguments: &Map<String, Value>,
    context: &McpToolContext,
    ability: Ability,
) -> laravel::Result<FlowTrigger> {
    let id = arguments::string(arguments, "trigger_id", "");
    let trigger = FlowTrigger::query()
        .filter(FlowTrigger::id.eq(&id))
        .filter(FlowTrigger::flow_id.is_in(exposed_flow_ids(context)))
        .with(FlowTrigger::flow)
        .first()
        .await?;
    let allowed = match &trigger {
        Some(trigger) if ability == Ability::Delete => context.user.can(FlowTriggerPolicy::delete, trigger).await?,
        Some(trigger) => context.user.can(FlowTriggerPolicy::update, trigger).await?,
        None => false,
    };

    match trigger {
        Some(trigger) if allowed => Ok(trigger),
        _ => Err(invalid("trigger_id", "Trigger not found or forbidden.")),
    }
}

async fn find_action(
    arguments: &Map<String, Value>,
    context: &McpToolContext,
    ability: Ability,
) -> laravel::Result<FlowAction> {
    let id = arguments::string(arguments, "action_id", "");
    let action = FlowAction::query()
        .filter(FlowAction::id.eq(&id))
        .filter(FlowAction::flow_id.is_in(exposed_flow_ids(context)))
        .with(FlowAction::flow)
        .first()
        .await?;
    let allowed = match &action {
        Some(action) if ability == Ability::Delete => context.user.can(FlowActionPolicy::delete, action).await?,
        Some(action) => context.user.can(FlowActionPolicy::update, action).await?,
        None => false,
    };

    match action {
        Some(action) if allowed => Ok(action),
        _ => Err(invalid("action_id", "Action not found or forbidden.")),
    }
}

fn exposed_flow_ids(context: &McpToolContext) -> db::Builder {
    db::table("flows")
        .select(["flows.id"])
        .filter(col("flows.workspace_id").eq(context.workspace.id.clone()))
        .filter(col("flows.available_in_mcp").eq(true))
}

/// A trigger's or action's current owner, scope and team.
struct Ownership<'a> {
    scope: &'a str,
    team_id: Option<&'a str>,
    owner_id: &'a str,
}

/// Keeps `scope` and `team_id` in `data` only when they change the resource's scope, which
/// requires the `manageScope` ability and an owner who fits the new scope.
async fn apply_scope(
    data: &mut Map<String, Value>,
    current: Ownership<'_>,
    can_manage_scope: impl Future<Output = laravel::Result<bool>>,
    workspace_id: &str,
) -> laravel::Result<()> {
    let scope = data
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or(current.scope)
        .to_owned();
    let team_id = if scope == "team" {
        data.get("team_id")
            .and_then(Value::as_str)
            .or(current.team_id)
            .map(str::to_owned)
    } else {
        None
    };

    if scope != current.scope || team_id.as_deref() != current.team_id {
        if !can_manage_scope.await? {
            return Err(invalid("scope", "The resource scope cannot be changed."));
        }
        assignment::ensure_owner_satisfies_scope(workspace_id, current.owner_id, &scope, team_id.as_deref()).await?;
        data.insert("scope".to_owned(), json!(scope));
        data.insert("team_id".to_owned(), json!(team_id));
    } else {
        data.shift_remove("team_id");
    }

    Ok(())
}

fn serialize_trigger(trigger: &FlowTrigger) -> Value {
    let raw_config = trigger.config.as_ref().filter(|config| coerce::is_array(config));
    let config = if trigger.kind == "cron" {
        json!({
            "cron_expression": raw_config
                .and_then(|config| coerce::get(config, "cron_expression"))
                .map_or(Value::Null, php_array),
        })
    } else {
        json!({
            "merge_post_data": raw_config.is_none_or(|config| {
                coerce::get(config, "merge_post_data").is_none_or(coerce::truthy)
            }),
        })
    };

    json!({
        "id": trigger.id,
        "flow_id": trigger.flow_id,
        "type": trigger.kind,
        "label": trigger.label,
        "group": trigger.group,
        "input_template": trigger.input_template.as_ref().map_or(Value::Null, php_array),
        "config": config,
        "is_active": trigger.is_active,
        "scope": trigger.scope,
        "team_id": trigger.team_id,
        "user_id": trigger.user_id,
        "last_triggered_at": trigger.last_triggered_at.as_ref().map(iso8601),
        "created_at": trigger.created_at.as_ref().map(iso8601),
        "updated_at": trigger.updated_at.as_ref().map(iso8601),
    })
}

fn serialize_action(action: &FlowAction) -> Value {
    let config = action.config.as_deref().filter(|config| coerce::is_array(config));
    let configured = |key: &str| {
        config
            .and_then(|config| coerce::get_str(config, key))
            .is_some_and(|value| !value.is_empty())
    };
    let header_names: Vec<&str> = config
        .and_then(|config| coerce::get(config, "headers"))
        .filter(|headers| coerce::is_array(headers))
        .and_then(coerce::array_values)
        .unwrap_or_default()
        .into_iter()
        .filter(|header| coerce::is_array(header))
        .filter_map(|header| coerce::get_str(header, "key"))
        .filter(|name| !name.is_empty() && *name != "0")
        .collect();

    json!({
        "id": action.id,
        "flow_id": action.flow_id,
        "type": action.kind,
        "label": action.label,
        "group": action.group,
        "is_active": action.is_active,
        "scope": action.scope,
        "team_id": action.team_id,
        "user_id": action.user_id,
        "fire_on_error": action.fire_on_error,
        "export_artifacts_screenshots": action.export_artifacts_screenshots,
        "export_artifacts_downloads": action.export_artifacts_downloads,
        "export_artifacts_recording": action.export_artifacts_recording,
        "configuration": {
            "url_configured": configured("url"),
            "signing_secret_configured": configured("secret"),
            "header_names": header_names,
        },
        "last_triggered_at": action.last_triggered_at.as_ref().map(iso8601),
        "created_at": action.created_at.as_ref().map(iso8601),
        "updated_at": action.updated_at.as_ref().map(iso8601),
    })
}

fn trigger_types() -> Vec<String> {
    vec!["webhook".to_owned(), "cron".to_owned()]
}

fn string_field(data: &Map<String, Value>, key: &str) -> Option<String> {
    data.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn nullable_boolean(value: &Value) -> Option<bool> {
    (!value.is_null()).then(|| boolean(value))
}

/// An array column's value as stored: `null` stays empty.
fn stored_array(value: &Value) -> Option<Value> {
    (!value.is_null()).then(|| php_array(value))
}

/// A decoded JSON array as PHP encodes it again: objects keyed `0..n`, and empty ones, become lists.
fn php_array(value: &Value) -> Value {
    match value {
        Value::Object(map) if coerce::is_list(value) => Value::Array(map.values().map(php_array).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(key, item)| (key.clone(), php_array(item))).collect()),
        Value::Array(items) => Value::Array(items.iter().map(php_array).collect()),
        other => other.clone(),
    }
}

fn output(key: &str, value: Value) -> McpToolOutput {
    let mut output = McpToolOutput::new();
    output.insert(key.to_owned(), value);

    output
}
