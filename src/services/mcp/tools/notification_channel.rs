use laravel::auth::Authorizable;
use laravel::db;
use serde_json::{Value, json};

use super::workspace::input::{self, Rule, check};
use super::workspace::resource::{group_filter, is_true, iso8601, object, trimmed, trimmed_or_null};
use super::{McpToolCall, McpToolContext, McpToolOutput, McpTools, arguments, invalid};
use crate::models::NotificationChannel;
use crate::policies::Ability;
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_view};
use crate::proprietary::policies::NotificationChannelPolicy;
use crate::proprietary::services::feature_flags;
use crate::support::coerce;

/// Registers the notification channel tools.
pub async fn register(tools: &mut McpTools) -> laravel::Result<()> {
    let channel_id = json!({ "type": "string", "description": "Channel ID returned by search_notification_channels." });

    tools.add(
        "search_notification_channels",
        "Search visible notification channels. Provider secrets and integration credentials are never returned.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "query": { "type": "string", "description": "Search name, provider, group, or ID." },
                "provider": { "type": "string" },
                "group": { "type": ["string", "null"], "description": "Exact group. Null selects ungrouped channels." },
                "scope": { "type": "string", "enum": ["user", "workspace", "team"] },
                "active_only": { "type": "boolean", "default": false },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
            },
        }),
        search,
    );
    tools.add(
        "get_notification_channel",
        "Get safe notification channel metadata and its integration identity without returning configuration secrets.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["channel_id"],
            "properties": { "channel_id": channel_id },
        }),
        get,
    );
    tools.add(
        "update_notification_channel",
        "Rename, regroup, or enable or disable a notification channel without changing provider configuration.",
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["channel_id"],
            "anyOf": [
                { "required": ["name"] },
                { "required": ["group"] },
                { "required": ["is_active"] },
            ],
            "properties": {
                "channel_id": channel_id,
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
    check(&arguments, "provider", &[Rule::Sometimes, Rule::String, Rule::Max(100)]).await?;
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
    let mut query = NotificationChannel::query()
        .filter(NotificationChannel::stale.eq(false))
        .with(NotificationChannel::messenger_integration)
        .with(NotificationChannel::user)
        .with(NotificationChannel::team)
        .filter(shared_view(&authorization, &SharedColumns::of("notification_channels")))
        .filter(group_filter(&arguments, "notification_channels.group"));
    let search = trimmed(&arguments, "query");
    if !search.is_empty() {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(notification_channels.id like {pattern} or notification_channels.name like {pattern} or notification_channels.provider like {pattern} or notification_channels.\"group\" like {pattern})"
        ));
    }
    let provider = trimmed(&arguments, "provider");
    if !provider.is_empty() {
        query = query.filter(NotificationChannel::provider.eq(&provider));
    }
    if let Some(scope) = arguments.get("scope").and_then(Value::as_str) {
        query = query.filter(NotificationChannel::scope.eq(scope));
    }
    if is_true(&arguments, "active_only") {
        query = query.filter(NotificationChannel::is_active.eq(true));
    }

    let mut channels = Vec::new();
    for channel in query
        .order_by(NotificationChannel::group.asc())
        .order_by(NotificationChannel::name.asc())
        .limit(input::int(&arguments, "limit", 20).max(0) as u64)
        .get()
        .await?
    {
        if context.user.can(NotificationChannelPolicy::view, &channel).await? {
            channels.push(serialize(&channel, &context).await?);
        }
    }

    Ok(object(json!({ "notification_channels": channels })))
}

async fn get(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let identifier = arguments::string(&call.arguments, "channel_id", "");
    let channel = channel(&identifier, &call.context, Ability::View).await?;

    Ok(object(
        json!({ "notification_channel": serialize(&channel, &call.context).await? }),
    ))
}

async fn update(call: McpToolCall) -> laravel::Result<McpToolOutput> {
    ensure_enabled().await?;
    let McpToolCall { arguments, context, .. } = call;
    check(&arguments, "channel_id", &[Rule::Required, Rule::String]).await?;
    check(&arguments, "name", &[Rule::Sometimes, Rule::String, Rule::Max(255)]).await?;
    check(
        &arguments,
        "group",
        &[Rule::Sometimes, Rule::Nullable, Rule::String, Rule::Max(100)],
    )
    .await?;
    check(&arguments, "is_active", &[Rule::Sometimes, Rule::Boolean]).await?;

    let identifier = arguments::string(&arguments, "channel_id", "");
    let mut channel = channel(&identifier, &context, Ability::Update).await?;
    let (name, group, is_active) = (
        arguments.get("name"),
        arguments.get("group"),
        arguments.get("is_active"),
    );
    if name.is_none() && group.is_none() && is_active.is_none() {
        return Err(invalid("channel", "Provide at least one channel change."));
    }
    let name = name.map(|name| coerce::trim(name.as_str().unwrap_or_default()).to_owned());
    if name.as_deref() == Some("") {
        return Err(invalid("name", "The channel name is required."));
    }

    let mut changes = channel.update();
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
    let channel = NotificationChannel::query()
        .filter(NotificationChannel::id.eq(&channel.id))
        .with(NotificationChannel::messenger_integration)
        .with(NotificationChannel::user)
        .with(NotificationChannel::team)
        .first()
        .await?
        .unwrap_or(channel);

    Ok(object(
        json!({ "notification_channel": serialize(&channel, &context).await? }),
    ))
}

/// The channel of the workspace when the user holds `ability` on it.
async fn channel(identifier: &str, context: &McpToolContext, ability: Ability) -> laravel::Result<NotificationChannel> {
    let channel = NotificationChannel::query()
        .filter(NotificationChannel::workspace_id.eq(&context.workspace.id))
        .filter(NotificationChannel::stale.eq(false))
        .filter(NotificationChannel::id.eq(identifier))
        .with(NotificationChannel::messenger_integration)
        .with(NotificationChannel::user)
        .with(NotificationChannel::team)
        .first()
        .await?;
    let allowed = match &channel {
        Some(channel) if ability == Ability::Update => {
            context.user.can(NotificationChannelPolicy::update, channel).await?
        }
        Some(channel) => context.user.can(NotificationChannelPolicy::view, channel).await?,
        None => false,
    };
    match channel {
        Some(channel) if allowed => Ok(channel),
        _ => Err(invalid(
            "channel_id",
            "Notification channel not found or not accessible.",
        )),
    }
}

async fn serialize(channel: &NotificationChannel, context: &McpToolContext) -> laravel::Result<Value> {
    let user = &context.user;

    Ok(json!({
        "id": channel.id,
        "name": channel.name,
        "provider": channel.provider,
        "group": channel.group,
        "is_active": channel.is_active,
        "integration_id": channel.messenger_integration_id,
        "integration_name": channel
            .messenger_integration
            .try_loaded()
            .and_then(Option::as_ref)
            .map(|integration| &integration.name),
        "scope": channel.scope,
        "owner_id": channel.user_id,
        "owner_name": channel.user.try_loaded().map(|owner| &owner.name),
        "team_id": channel.team_id,
        "team_name": channel.team.try_loaded().and_then(Option::as_ref).map(|team| &team.name),
        "created_at": iso8601(channel.created_at.as_ref()),
        "updated_at": iso8601(channel.updated_at.as_ref()),
        "capabilities": {
            "view": user.can(NotificationChannelPolicy::view, channel).await?,
            "update_metadata": user.can(NotificationChannelPolicy::update, channel).await?,
        },
    }))
}

async fn ensure_enabled() -> laravel::Result<()> {
    if !feature_flags::enabled("messenger_enabled").await? {
        return Err(invalid(
            "notification_channels",
            "Notification channels are disabled for this workspace.",
        ));
    }

    Ok(())
}
