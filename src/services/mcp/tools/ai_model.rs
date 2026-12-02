use laravel::auth::Authorizable;
use laravel::db::{self, col};
use serde_json::{Map, Value, json};

use super::workspace::input::{self, Rule, check};
use super::workspace::resource::{group_filter, is_true, iso8601, object, trimmed, trimmed_or_null};
use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid};
use crate::models::AiModel;
use crate::policies::Ability;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::policies::AiModelPolicy;
use crate::proprietary::services::feature_flags;
use crate::support::coerce;

/// Registers the AI Model tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let model_id = json!({ "type": "string", "description": "AI Model resource ID returned by search_ai_models." });

    tools.add(
        "search_ai_models",
        "Search visible AI Model resources and return provider, model ID, capabilities, group, scope, and availability.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "query": { "type": "string", "description": "Search name, provider model ID, group, or resource ID." },
                "capability": { "type": "string", "description": "Require a capability such as text, image, audio, or tools." },
                "group": { "type": ["string", "null"], "description": "Exact group. Null selects ungrouped models." },
                "scope": { "type": "string", "enum": ["user", "workspace", "team"] },
                "active_only": { "type": "boolean", "default": false },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
            },
        }),
        search,
    );
    tools.add(
        "get_ai_model",
        "Get safe AI Model metadata, provider integration identity, capabilities, scope, and permissions.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["ai_model_id"],
            "properties": { "ai_model_id": model_id },
        }),
        get,
    );
    tools.add(
        "update_ai_model",
        "Rename, regroup, or enable or disable an AI Model resource without changing its provider integration.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["ai_model_id"],
            "anyOf": [
                { "required": ["name"] },
                { "required": ["group"] },
                { "required": ["is_active"] },
            ],
            "properties": {
                "ai_model_id": model_id,
                "name": { "type": "string", "minLength": 1, "maxLength": 255 },
                "group": { "type": ["string", "null"], "maxLength": 100 },
                "is_active": { "type": "boolean" },
            },
        }),
        update,
    );

    Ok(())
}

async fn search(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "query", &[Rule::Sometimes, Rule::String, Rule::Max(255)]).await?;
    check(
        &arguments,
        "capability",
        &[
            Rule::Sometimes,
            Rule::String,
            Rule::Max(100),
            Rule::Regex(r"\A[a-zA-Z0-9_-]+\n?\z"),
        ],
    )
    .await?;
    check(
        &arguments,
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(
        &arguments,
        "scope",
        &[Rule::Sometimes, Rule::String, Rule::In(&["user", "workspace", "team"])],
    )
    .await?;
    check(&arguments, "active_only", &[Rule::Sometimes, Rule::Boolean]).await?;
    check(
        &arguments,
        "limit",
        &[Rule::Sometimes, Rule::Integer, Rule::Min(1), Rule::Max(100)],
    )
    .await?;

    let authorization = AuthorizationContext::for_workspace(&context.user, &context.workspace.id).await?;
    let mut query = AiModel::query()
        .filter(AiModel::stale.eq(false))
        .with(AiModel::ai_integration)
        .with(AiModel::user)
        .with(AiModel::team)
        .filter(shared_view(&authorization, &SharedColumns::of("ai_models")))
        .filter(group_filter(&arguments, "ai_models.group"));
    let search = trimmed(&arguments, "query");
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(ai_models.id like {pattern} or ai_models.name like {pattern} or ai_models.ai_model_id like {pattern} or ai_models.\"group\" like {pattern})"
        ));
    }
    let capability = trimmed(&arguments, "capability");
    if !capability.is_empty() {
        query = query.filter(col(format!("ai_models.capabilities->{capability}")).json_contains(true));
    }
    if let Some(scope) = arguments.get("scope").and_then(Value::as_str) {
        query = query.filter(AiModel::scope.eq(scope));
    }
    if is_true(&arguments, "active_only") {
        query = query.filter(AiModel::is_active.eq(true));
    }

    let mut models = Vec::new();
    for model in query
        .order_by(AiModel::group.asc())
        .order_by(AiModel::name.asc())
        .limit(input::int(&arguments, "limit", 20).max(0) as u64)
        .get()
        .await?
    {
        if context.user.can(AiModelPolicy::view, &model).await? {
            models.push(serialize(&model, &context).await?);
        }
    }

    Ok(object(json!({ "ai_models": models })))
}

async fn get(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let identifier = arguments::string(&call.arguments, "ai_model_id", "");
    let model = model(&identifier, &call.context, Ability::View).await?;

    Ok(object(json!({ "ai_model": serialize(&model, &call.context).await? })))
}

async fn update(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "ai_model_id", &[Rule::Required, Rule::String]).await?;
    check(&arguments, "name", &[Rule::Sometimes, Rule::String, Rule::Max(255)]).await?;
    check(
        &arguments,
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(&arguments, "is_active", &[Rule::Sometimes, Rule::Boolean]).await?;

    let identifier = arguments::string(&arguments, "ai_model_id", "");
    let mut model = model(&identifier, &context, Ability::Update).await?;
    let (name, group, is_active) = (
        arguments.get("name"),
        arguments.get("group"),
        arguments.get("is_active"),
    );
    if name.is_none() && group.is_none() && is_active.is_none() {
        return Err(invalid("ai_model", "Provide at least one AI Model change."));
    }
    let name = name.map(|name| coerce::trim(name.as_str().unwrap_or_default()).to_owned());
    if name.as_deref() == Some("") {
        return Err(invalid("name", "The AI Model name is required."));
    }

    let mut changes = model.update();
    if let Some(name) = name {
        changes = changes.name(name);
    }
    if let Some(group) = group {
        changes = changes.group(trimmed_or_null(group));
    }
    if let Some(is_active) = is_active {
        changes = changes.is_active(coerce::to_bool(is_active));
    }
    changes.await?;
    let model = AiModel::query()
        .filter(AiModel::id.eq(&model.id))
        .with(AiModel::ai_integration)
        .with(AiModel::user)
        .with(AiModel::team)
        .first()
        .await?
        .unwrap_or(model);

    Ok(object(json!({ "ai_model": serialize(&model, &context).await? })))
}

/// The AI Model of the workspace when the user holds `ability` on it.
async fn model(identifier: &str, context: &McpToolContext, ability: Ability) -> laravel::Result<AiModel> {
    let model = AiModel::query()
        .filter(AiModel::workspace_id.eq(&context.workspace.id))
        .filter(AiModel::stale.eq(false))
        .filter(AiModel::id.eq(identifier))
        .with(AiModel::ai_integration)
        .with(AiModel::user)
        .with(AiModel::team)
        .first()
        .await?;
    let allowed = match &model {
        Some(model) if ability == Ability::Update => context.user.can(AiModelPolicy::update, model).await?,
        Some(model) => context.user.can(AiModelPolicy::view, model).await?,
        None => false,
    };
    match model {
        Some(model) if allowed => Ok(model),
        _ => Err(invalid("ai_model_id", "AI Model not found or not accessible.")),
    }
}

async fn serialize(model: &AiModel, context: &McpToolContext) -> laravel::Result<Value> {
    let integration = model.ai_integration.try_loaded();
    let user = &context.user;

    Ok(json!({
        "id": model.id,
        "name": model.name,
        "provider_model_id": model.ai_model_id,
        "capabilities": capabilities(&model.capabilities),
        "group": model.group,
        "is_active": model.is_active,
        "integration_id": model.ai_integration_id,
        "integration_name": integration.map(|integration| &integration.name),
        "provider": integration.map(|integration| &integration.provider),
        "scope": model.scope,
        "owner_id": model.user_id,
        "owner_name": model.user.try_loaded().map(|owner| &owner.name),
        "team_id": model.team_id,
        "team_name": model.team.try_loaded().and_then(Option::as_ref).map(|team| &team.name),
        "created_at": iso8601(model.created_at.as_ref()),
        "updated_at": iso8601(model.updated_at.as_ref()),
        "permissions": {
            "view": user.can(AiModelPolicy::view, model).await?,
            "use": user.can(AiModelPolicy::r#use, model).await?,
            "update_metadata": user.can(AiModelPolicy::update, model).await?,
        },
    }))
}

/// The named capabilities that hold a boolean; an empty set is an empty list.
fn capabilities(stored: &Value) -> Value {
    let Value::Object(entries) = stored else {
        return json!([]);
    };
    let flags: Map<String, Value> = entries
        .iter()
        .filter(|(key, value)| value.is_boolean() && !is_integer_key(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();

    if flags.is_empty() {
        json!([])
    } else {
        Value::Object(flags)
    }
}

/// Whether an array key reads as an integer, which arrays store as a number rather than a name.
fn is_integer_key(key: &str) -> bool {
    let digits = key.strip_prefix('-').unwrap_or(key);

    !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && key != "-0"
        && key.parse::<i64>().is_ok()
}

async fn ensure_enabled() -> laravel::Result<()> {
    if !feature_flags::enabled("ai_enabled").await? {
        return Err(invalid("ai_models", "AI Models are disabled for this workspace."));
    }

    Ok(())
}
