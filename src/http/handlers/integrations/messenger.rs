use laravel::prelude::*;
use laravel::validation::{Rule, Rules, ValidatesRequest, invalid};
use serde_json::{Map, Value, json};

use crate::dto::integration::MessengerConfig;
use crate::enums::{IntegrationCategoryEnum, IntegrationMessengerProviderEnum};
use crate::http::CurrentContext;
use crate::http::handlers::notification_channels::usages::find_flows_using_channels;
use crate::models::{Integration, NotificationChannel, User, Workspace};
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::services::integration::messenger;

#[laravel::input]
pub struct ValidateMessenger {
    integration_id: Option<String>,
    #[validate(required_without(integration_id))]
    provider: Option<String>,
    #[validate(required_without(integration_id))]
    config: Option<Map<String, Value>>,
}

impl ValidatesRequest for ValidateMessenger {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("provider", [Rule::one_of(IntegrationMessengerProviderEnum::values())]))
    }
}

#[laravel::input]
pub struct TestMessage {
    #[validate(required)]
    chat_id: String,
    #[validate(max_length(1000))]
    message: Option<String>,
}

impl ValidatesRequest for TestMessage {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

pub async fn validate(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("messenger_enabled").await?;
    let input: ValidateMessenger = request.validate().await?;

    let result = match input.integration_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => {
            let Some(integration) = find_workspace_integration(&workspace.id, id).await? else {
                invalid!(integration_id => "The selected integration id is invalid.");
            };
            feature_flags::abort_if_integration_unavailable(&integration).await?;
            user.authorize(IntegrationPolicy::r#use, &integration).await?;
            ensure_category(&integration, IntegrationCategoryEnum::Messenger)?;

            let config = match input.config.filter(|config| !config.is_empty()) {
                Some(config) => integration.merge_config_preserving_blank(config),
                None => integration.config_map(),
            };
            messenger::validate_config(
                integration.messenger_provider()?,
                &MessengerConfig::from_array(Value::Object(config)),
            )
            .await
        }
        None => {
            let provider = input
                .provider
                .as_deref()
                .and_then(IntegrationMessengerProviderEnum::try_from_value)
                .ok_or_else(|| laravel::abort_with(422, "A messenger provider is required."))?;
            let config = input
                .config
                .ok_or_else(|| laravel::abort_with(422, "Messenger configuration is required."))?;

            messenger::validate_config(provider, &MessengerConfig::from_array(Value::Object(config))).await
        }
    };

    Ok(Json(serde_json::to_value(result)?))
}

pub async fn detect_chats(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_integration_unavailable(&integration).await?;
    authorize_integration(&user, &workspace, &integration, Ability::Use).await?;
    ensure_category(&integration, IntegrationCategoryEnum::Messenger)?;

    let result = messenger::detect_chats(integration.messenger_provider()?, &integration.messenger_config()).await;

    Ok(Json(serde_json::to_value(result)?))
}

pub async fn test(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_integration_unavailable(&integration).await?;
    authorize_integration(&user, &workspace, &integration, Ability::Use).await?;
    ensure_category(&integration, IntegrationCategoryEnum::Messenger)?;

    let input: TestMessage = request.validate().await?;
    let result = messenger::send_test_message(
        integration.messenger_provider()?,
        &integration.messenger_config(),
        &input.chat_id,
        input.message.as_deref().unwrap_or("Test message from Puppetflow"),
    )
    .await;

    Ok(Json(serde_json::to_value(result)?))
}

pub async fn usages(
    CurrentContext { user, workspace, .. }: CurrentContext,
    integration: Integration,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_stale(integration.stale)?;
    authorize_integration(&user, &workspace, &integration, Ability::Update).await?;
    ensure_category(&integration, IntegrationCategoryEnum::Messenger)?;

    let channels = NotificationChannel::query()
        .filter(NotificationChannel::messenger_integration_id.eq(&integration.id))
        .filter(NotificationChannel::stale.eq(false))
        .get()
        .await?;
    let channel_ids: Vec<String> = channels.iter().map(|channel| channel.id.clone()).collect();
    let flows = if channel_ids.is_empty() {
        Vec::new()
    } else {
        find_flows_using_channels(&channel_ids, &integration.workspace_id, &user).await?
    };

    let channels: Vec<Value> = channels
        .iter()
        .map(|channel| {
            json!({
                "id": channel.id,
                "name": channel.name,
                "provider": channel.provider,
                "scope": channel.scope,
            })
        })
        .collect();

    Ok(Json(json!({ "channels": channels, "flows": flows })))
}

pub(crate) enum Ability {
    Use,
    Update,
}

/// Authorizes `ability` on an integration of the current workspace, which is a 404 otherwise.
pub(crate) async fn authorize_integration(
    user: &User,
    workspace: &Workspace,
    integration: &Integration,
    ability: Ability,
) -> laravel::Result<()> {
    laravel::abort_unless(integration.workspace_id == workspace.id, 404)?;

    match ability {
        Ability::Use => user.authorize(IntegrationPolicy::r#use, integration).await,
        Ability::Update => user.authorize(IntegrationPolicy::update, integration).await,
    }
}

pub(crate) fn ensure_category(integration: &Integration, category: IntegrationCategoryEnum) -> laravel::Result<()> {
    laravel::abort_unless(integration.category == category, 422)
}

pub(crate) async fn find_workspace_integration(workspace_id: &str, id: &str) -> laravel::Result<Option<Integration>> {
    Integration::query()
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::id.eq(id))
        .first()
        .await
}
