use std::collections::HashMap;

use laravel::db;
use laravel::http::StatusCode;
use laravel::inertia::{self, Page, props};
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::{Map, Value, json};

use crate::enums::IntegrationCategoryEnum;
use crate::http::handlers::ai_models::summary::{self, BulkIds};
use crate::http::{CurrentContext, FlashMessage};
use crate::models::{Integration, NotificationChannel, User};
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use, shared_view};
use crate::proprietary::authorization::{assignment, scope};
use crate::proprietary::policies::{IntegrationPolicy, NotificationChannelPolicy};
use crate::proprietary::services::feature_flags;
use crate::rules::{AllowedScope, ExistsIn, PhpArray, PhpNullableString, PhpString, PhpStringValue};
use crate::services::explorer::ownership;
use crate::services::notification;
use crate::support::ids;
use crate::support::json_column::{self, JsonText};

use super::usages::find_flows_using_channels;

#[laravel::query]
pub struct ChannelFilters {
    search: Option<String>,
    group: Option<String>,
    scope: Option<String>,
}

/// Every field is untyped so that the input always decodes and [`ValidatesRequest::rules`] can
/// check `config.chat_id` in PHP's order, even when `config` is missing or isn't an object.
#[laravel::input]
pub struct StoreChannel {
    name: Option<Value>,
    messenger_integration_id: Option<Value>,
    config: Option<Value>,
    scope: Option<Value>,
    team_id: Option<Value>,
    group: Option<Value>,
    user_id: Option<Value>,
}

impl ValidatesRequest for StoreChannel {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, _rules: Rules) -> laravel::Result<Rules> {
        Ok(Rules::new()
            .field(
                "name",
                [Rule::required(), Rule::custom(PhpStringValue), Rule::max_length(255)],
            )
            .field(
                "messenger_integration_id",
                [Rule::required(), Rule::custom(PhpStringValue)],
            )
            .field("config", [Rule::required(), Rule::custom(PhpArray)])
            .field("config.chat_id", [Rule::required(), Rule::custom(PhpStringValue)])
            .field("config.chat_name", [Rule::custom(PhpNullableString)])
            .field("scope", [Rule::custom(AllowedScope::user())])
            .field("team_id", [Rule::custom(PhpNullableString)])
            .field("group", [Rule::custom(PhpNullableString), Rule::max_length(100)])
            .nullable("group")
            .field(
                "user_id",
                [Rule::custom(PhpNullableString), Rule::custom(ExistsIn::id("users"))],
            ))
    }
}

fn input_string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

#[laravel::input]
pub struct UpdateChannel {
    #[validate(PhpString, max_length(255))]
    name: Sometimes<String>,
    messenger_integration_id: Sometimes<String>,
    config: Sometimes<Map<String, Value>>,
    is_active: Sometimes<bool>,
    #[validate(AllowedScope::user())]
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(max_length(100))]
    group: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateChannel {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

pub async fn index(
    CurrentContext {
        user,
        workspace,
        authorization,
    }: CurrentContext,
    Query(filters): Query<ChannelFilters>,
) -> laravel::Result<Page> {
    let workspace_id = workspace.id.as_str();
    let is_admin = scope::is_administrator(&authorization);
    let filters_prop = json!({
        "search": filters.search.clone().unwrap_or_default(),
        "group": filters.group,
        "scope": filters.scope,
    });

    if !feature_flags::enabled("messenger_enabled").await? {
        return Ok(inertia::render(
            "Channels/Channels",
            props! {
                channels => Vec::<Value>::new(),
                groups => Vec::<String>::new(),
                messengerIntegrations => Vec::<Value>::new(),
                teams => Vec::<Value>::new(),
                filters => filters_prop,
                isAdmin => is_admin,
            },
        ));
    }

    let mut query = visible_channels(&authorization).with((
        NotificationChannel::user,
        NotificationChannel::messenger_integration,
        NotificationChannel::team,
    ));
    if let Some(search) = filters.search.as_deref().filter(|search| !search.is_empty()) {
        let pattern = format!("%{search}%");
        query = query.filter(db::raw!(
            "(name like {pattern} or provider like {pattern} or \"group\" like {pattern})"
        ));
    }
    match filters.group.as_deref() {
        Some("__ungrouped__") => query = query.filter(NotificationChannel::group.is_null()),
        Some(group) if !group.is_empty() => query = query.filter(NotificationChannel::group.eq(group)),
        _ => {}
    }
    if let Some(condition) =
        summary::ownership_scope_filter(filters.scope.as_deref().unwrap_or_default(), workspace_id, &user.id).await?
    {
        query = query.filter(condition);
    }

    let channels = query
        .order_by(db::raw!("COALESCE(\"group\", '')"))
        .order_by(NotificationChannel::name)
        .get()
        .await?;

    let roles =
        ownership::owner_workspace_roles(workspace_id, channels.iter().map(|channel| channel.user_id.clone())).await?;
    let mut channel_values = Vec::with_capacity(channels.len());
    for channel in &channels {
        let can_use = user.can(NotificationChannelPolicy::r#use, channel).await?;
        let mut map = channel_json(channel, &roles, can_use.then(|| chat_config(channel)));
        crate::support::json::insert_after(&mut map, "owner_workspace_role", "can_use", Value::Bool(can_use));
        channel_values.push(Value::Object(map));
    }

    let mut groups: Vec<String> = visible_channels(&authorization)
        .filter(NotificationChannel::group.is_not_null())
        .distinct()
        .pluck(NotificationChannel::group)
        .await?
        .into_iter()
        .flatten()
        .collect();
    groups.sort();
    groups.dedup();

    let messenger_integrations: Vec<Value> = Integration::query()
        .filter(Integration::category.eq(IntegrationCategoryEnum::Messenger))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .filter(shared_use(&authorization, &SharedColumns::of("integrations")))
        .order_by(Integration::provider)
        .order_by(Integration::name)
        .get()
        .await?
        .iter()
        .map(|integration| summary::integration(Some(integration), false))
        .collect();

    Ok(inertia::render(
        "Channels/Channels",
        props! {
            channels => channel_values,
            groups => groups,
            messengerIntegrations => messenger_integrations,
            teams => summary::teams(workspace_id).await?,
            filters => filters_prop,
            isAdmin => is_admin,
        },
    ))
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Response> {
    feature_flags::abort_if_disabled("messenger_enabled").await?;
    let expects_json = request.expects_json();
    let input: StoreChannel = request.validate().await?;
    let workspace_id = workspace.id.as_str();
    let team_id =
        ownership::resolve_workspace_team_id(input_string(input.team_id.as_ref()).as_deref(), workspace_id).await?;

    let scope = input_string(input.scope.as_ref()).unwrap_or_else(|| "user".to_owned());
    let requested_owner = input_string(input.user_id.as_ref());
    let owner_id =
        ownership::resolve_owner_id(&user, workspace_id, &user.id, requested_owner.as_deref(), "user_id").await?;
    let team_id = if scope == "team" { team_id } else { None };
    assignment::validate(workspace_id, &owner_id, &scope, team_id.as_deref(), None, None).await?;

    let integration_id = input_string(input.messenger_integration_id.as_ref()).unwrap_or_default();
    let integration = messenger_integration(workspace_id, &integration_id).await?;
    user.authorize(IntegrationPolicy::r#use, &integration).await?;

    let channel = create!(NotificationChannel {
        id: ids::generate(NotificationChannel::ID_PREFIX),
        name: input_string(input.name.as_ref()).unwrap_or_default(),
        provider: &integration.provider,
        messenger_integration_id: Some(integration.id.clone()),
        config: input.config,
        scope: scope,
        team_id: team_id,
        group: input_string(input.group.as_ref()).filter(|group| !group.is_empty()),
        workspace_id: workspace_id,
        user_id: owner_id,
    })
    .await?;

    if expects_json {
        return Ok((
            StatusCode::CREATED,
            Json(json!({
                "channel": {
                    "id": channel.id,
                    "name": channel.name,
                    "config": chat_config(&channel),
                    "messenger_integration_id": integration.id,
                },
            })),
        )
            .into_response());
    }

    Ok(Redirect::back().with_success("Channel created.").into_response())
}

pub async fn show(CurrentContext { user, .. }: CurrentContext, request: Request) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("messenger_enabled").await?;
    let mut channel = bound_channel(&request).await?;
    feature_flags::abort_if_stale(channel.stale)?;
    user.authorize(NotificationChannelPolicy::update, &channel).await?;

    channel
        .load((
            NotificationChannel::user,
            NotificationChannel::messenger_integration,
            NotificationChannel::team,
        ))
        .await?;
    let roles = ownership::owner_workspace_roles(&channel.workspace_id, [channel.user_id.clone()]).await?;

    Ok(Json(json!({
        "channel": channel_json(&channel, &roles, Some(chat_config(&channel))),
    })))
}

pub async fn update(CurrentContext { user, .. }: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("messenger_enabled").await?;
    let channel = bound_channel(&request).await?;
    feature_flags::abort_if_stale(channel.stale)?;
    user.authorize(NotificationChannelPolicy::update, &channel).await?;

    let mut input: UpdateChannel = request.validate().await?;
    let workspace_id = channel.workspace_id.clone();
    if let Sometimes::Present(team_id) = &input.team_id {
        input.team_id =
            Sometimes::Present(ownership::resolve_workspace_team_id(team_id.as_deref(), &workspace_id).await?);
    }

    let scope_changed = input.scope.present().is_some_and(|scope| *scope != channel.scope);
    let team_changed = input
        .team_id
        .present()
        .is_some_and(|team_id| *team_id != channel.team_id);
    if scope_changed || team_changed {
        user.authorize(NotificationChannelPolicy::manage_scope, &channel)
            .await?;
    }

    let requested_owner = input.user_id.present().cloned().flatten();
    let owner_id = ownership::resolve_owner_id(
        &user,
        &workspace_id,
        &channel.user_id,
        requested_owner.as_deref(),
        "user_id",
    )
    .await?;

    let target_scope = input.scope.present().cloned().unwrap_or_else(|| channel.scope.clone());
    let mut target_team_id = None;
    if target_scope == "team" {
        target_team_id = input
            .team_id
            .present()
            .cloned()
            .flatten()
            .or_else(|| channel.team_id.clone());
        input.team_id = Sometimes::Present(target_team_id.clone());
    } else if !input.scope.is_missing() || !input.team_id.is_missing() {
        input.team_id = Sometimes::Present(None);
    }

    let integration = match input.messenger_integration_id.present() {
        Some(id) => {
            let integration = messenger_integration(&workspace_id, id).await?;
            user.authorize(IntegrationPolicy::r#use, &integration).await?;
            Some(integration)
        }
        None => None,
    };

    let mut channel = channel;
    db::transaction(async move |_| {
        assignment::validate(
            &workspace_id,
            &owner_id,
            &target_scope,
            target_team_id.as_deref(),
            None,
            None,
        )
        .await?;

        json_column::update(&mut channel, |channel| {
            if let Sometimes::Present(name) = &input.name {
                channel.name = name.clone();
            }
            if let Some(integration) = &integration {
                channel.messenger_integration_id = Some(integration.id.clone());
                channel.provider = integration.provider.clone();
            }
            if let Sometimes::Present(config) = &input.config {
                channel.config = JsonText(Some(Value::Object(config.clone())));
            }
            if let Sometimes::Present(is_active) = input.is_active {
                channel.is_active = is_active;
            }
            if let Sometimes::Present(scope) = &input.scope {
                channel.scope = scope.clone();
            }
            if let Sometimes::Present(team_id) = &input.team_id {
                channel.team_id = team_id.clone();
            }
            if let Sometimes::Present(group) = &input.group {
                channel.group = group.clone().filter(|group| !group.is_empty());
            }
            if requested_owner.is_some() {
                channel.user_id = owner_id.clone();
            }
        })
        .await?;

        Ok(())
    })
    .await?;

    Ok(Redirect::back().with_success("Channel updated."))
}

pub async fn usages(CurrentContext { user, .. }: CurrentContext, request: Request) -> laravel::Result<Json<Value>> {
    let channel = bound_channel(&request).await?;
    feature_flags::abort_if_stale(channel.stale)?;
    user.authorize(NotificationChannelPolicy::update, &channel).await?;

    let ids = [channel.id.clone()];
    let usages = find_flows_using_channels(&ids, &channel.workspace_id, &user).await?;

    Ok(Json(Value::Array(usages)))
}

pub async fn destroy(CurrentContext { user, .. }: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    let channel = bound_channel(&request).await?;
    user.authorize(NotificationChannelPolicy::update, &channel).await?;

    channel.delete().await?;

    Ok(Redirect::back().with_success("Channel deleted."))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Redirect> {
    let input: BulkIds = request.validate().await?;
    input.ensure_exist("notification_channels", &workspace.id).await?;

    let channels = NotificationChannel::query()
        .filter(NotificationChannel::id.is_in(&input.ids))
        .order_by(NotificationChannel::id)
        .get()
        .await?;
    for channel in &channels {
        user.authorize(NotificationChannelPolicy::update, channel).await?;
    }

    let count = channels.len();
    db::transaction_with_attempts(3, async |_| {
        for channel in &channels {
            channel.clone().delete().await?;
        }

        Ok(())
    })
    .await?;

    let message = if count == 1 {
        "Channel deleted.".to_owned()
    } else {
        format!("{count} channels deleted.")
    };

    Ok(Redirect::back().with_success(message))
}

pub async fn test(CurrentContext { user, .. }: CurrentContext, request: Request) -> laravel::Result<Redirect> {
    feature_flags::abort_if_disabled("messenger_enabled").await?;
    let channel = bound_channel(&request).await?;
    feature_flags::abort_if_stale(channel.stale)?;
    user.authorize(NotificationChannelPolicy::r#use, &channel).await?;

    let result = notification::send_message(&channel, &user, "Test notification from Puppetflow").await?;
    if result.ok {
        return Ok(Redirect::back().with_success("Test message sent!"));
    }

    Ok(Redirect::back().with_error(format!(
        "Failed to send: {}",
        result.error.as_deref().unwrap_or("unknown error")
    )))
}

pub async fn suggestions(
    CurrentContext {
        workspace,
        authorization,
        ..
    }: CurrentContext,
) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("messenger_enabled").await? {
        return Ok(Json(json!([])));
    }

    let channels = NotificationChannel::query()
        .filter(NotificationChannel::is_active.eq(true))
        .filter(NotificationChannel::stale.eq(false))
        .filter(shared_use(&authorization, &SharedColumns::of("notification_channels")))
        .with(NotificationChannel::team)
        .order_by(NotificationChannel::name)
        .get()
        .await?;

    let suggestions = channels
        .iter()
        .map(|channel| {
            let destination = channel
                .config_value("chat_name")
                .filter(|value| !value.is_null())
                .or_else(|| channel.config_value("chat_id").filter(|value| !value.is_null()))
                .unwrap_or_else(|| json!(""));

            json!({
                "id": channel.id,
                "name": channel.name,
                "provider": channel.provider,
                "scope": channel.scope,
                "team_name": channel.team.try_loaded().and_then(Option::as_ref).map(|team| team.name.clone()),
                "destination": destination,
                "can_manage": scope::can_manage(&authorization, &workspace.id, Some(&channel.user_id)),
            })
        })
        .collect();

    Ok(Json(Value::Array(suggestions)))
}

pub async fn setup_status(CurrentContext { authorization, .. }: CurrentContext) -> laravel::Result<Json<Value>> {
    if !feature_flags::enabled("messenger_enabled").await? {
        return Ok(Json(json!({ "has_messenger_integration": false })));
    }

    let exists = Integration::query()
        .filter(Integration::category.eq(IntegrationCategoryEnum::Messenger))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .filter(shared_use(&authorization, &SharedColumns::of("integrations")))
        .exists()
        .await?;

    Ok(Json(json!({ "has_messenger_integration": exists })))
}

async fn bound_channel(request: &Request) -> laravel::Result<NotificationChannel> {
    request.model::<NotificationChannel>("channel").await
}

fn visible_channels(
    authorization: &crate::proprietary::authorization::AuthorizationContext,
) -> db::Builder<NotificationChannel> {
    NotificationChannel::query()
        .filter(NotificationChannel::stale.eq(false))
        .filter(shared_view(authorization, &SharedColumns::of("notification_channels")))
}

async fn messenger_integration(workspace_id: &str, id: &str) -> laravel::Result<Integration> {
    Integration::query()
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::id.eq(id))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Messenger))
        .filter(Integration::stale.eq(false))
        .first()
        .await?
        .or_abort(404)
}

fn chat_config(channel: &NotificationChannel) -> Value {
    json!({
        "chat_id": channel.config_value("chat_id").unwrap_or(Value::Null),
        "chat_name": channel.config_value("chat_name").unwrap_or(Value::Null),
    })
}

/// A channel as the channels page lists it, with only the chat of its config when visible.
fn channel_json(
    channel: &NotificationChannel,
    roles: &HashMap<String, String>,
    config: Option<Value>,
) -> Map<String, Value> {
    let mut map = summary::attributes(
        channel,
        &["workspace", "user", "team", "messenger_integration"],
        &[
            ("created_at", channel.created_at.as_ref()),
            ("updated_at", channel.updated_at.as_ref()),
        ],
    );
    crate::support::json::insert_after(&mut map, "provider", "config", config.unwrap_or(Value::Null));
    summary::with_owner_role(&mut map, roles, Some(&channel.user_id));
    map.insert("user".to_owned(), summary::user(channel.user.try_loaded()));
    map.insert(
        "messenger_integration".to_owned(),
        summary::integration(
            channel.messenger_integration.try_loaded().and_then(Option::as_ref),
            false,
        ),
    );
    map.insert(
        "team".to_owned(),
        summary::team(channel.team.try_loaded().and_then(Option::as_ref)),
    );

    map
}
