use laravel::http::client::{self, Error as ClientError, Response};
use laravel::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};

use crate::dto::integration::{IntegrationValidationResult, MessengerConfig};
use crate::enums::IntegrationMessengerProviderEnum;
use crate::models::Integration;
use crate::services::notification::{SendResult, drivers};

const DISCORD_API: &str = "https://discord.com/api/v10";
const SLACK_API: &str = "https://slack.com/api";
const TELEGRAM_API: &str = "https://api.telegram.org/bot";
const TIMEOUT_SECONDS: i64 = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DetectedChats {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channels: Option<Vec<Chat>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl DetectedChats {
    fn channels(channels: Vec<Chat>) -> Self {
        Self {
            ok: true,
            channels: Some(channels),
            ..Self::default()
        }
    }

    fn chat(chat_id: String, chat_name: String) -> Self {
        Self {
            ok: true,
            chat_id: Some(chat_id),
            chat_name: Some(chat_name),
            ..Self::default()
        }
    }

    fn failed(error: impl Into<String>) -> Self {
        Self {
            error: Some(error.into()),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Chat {
    pub id: String,
    pub name: String,
}

impl Integration {
    pub fn messenger_provider(&self) -> laravel::Result<IntegrationMessengerProviderEnum> {
        self.provider
            .parse()
            .map_err(|error: crate::enums::UnknownCase| laravel::Error::msg(error.to_string()))
    }

    pub fn messenger_config(&self) -> MessengerConfig {
        MessengerConfig::from_array(self.config.as_deref().cloned())
    }
}

/// Checks the integration's bot token, then the provider credentials.
pub async fn validate(integration: &Integration) -> laravel::Result<IntegrationValidationResult> {
    let provider = integration.messenger_provider()?;

    Ok(validate_config(provider, &integration.messenger_config()).await)
}

/// Checks a bot token and the provider credentials of a config that may not be saved yet.
pub async fn validate_config(
    provider: IntegrationMessengerProviderEnum,
    config: &MessengerConfig,
) -> IntegrationValidationResult {
    let token_check = check(provider, &config.token()).await;
    if !token_check.valid {
        return token_check;
    }

    validate_credentials(provider, config).await
}

pub async fn validate_credentials(
    provider: IntegrationMessengerProviderEnum,
    config: &MessengerConfig,
) -> IntegrationValidationResult {
    check(provider, &config.token()).await
}

pub async fn check(provider: IntegrationMessengerProviderEnum, token: &str) -> IntegrationValidationResult {
    if token.trim().is_empty() {
        return IntegrationValidationResult::failure("Bot token is required.");
    }

    match provider {
        IntegrationMessengerProviderEnum::Discord => check_discord(token).await,
        IntegrationMessengerProviderEnum::Slack => check_slack(token).await,
        IntegrationMessengerProviderEnum::Telegram => check_telegram(token).await,
    }
}

pub async fn detect_chats(provider: IntegrationMessengerProviderEnum, config: &MessengerConfig) -> DetectedChats {
    let token = config.token();
    let detected = match provider {
        IntegrationMessengerProviderEnum::Discord => discord_channels(&token).await,
        IntegrationMessengerProviderEnum::Slack => slack_channels(&token).await,
        IntegrationMessengerProviderEnum::Telegram => telegram_chat(&token).await,
    };

    detected.unwrap_or_else(|error| DetectedChats::failed(error.to_string()))
}

pub async fn send_test_message(
    provider: IntegrationMessengerProviderEnum,
    config: &MessengerConfig,
    chat_id: &str,
    message: &str,
) -> SendResult {
    drivers::send(provider.value(), &config.token(), chat_id, message).await
}

async fn check_discord(token: &str) -> IntegrationValidationResult {
    let response = match client::get(format!("{DISCORD_API}/users/@me"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .header("Authorization", format!("Bot {token}"))
        .await
    {
        Ok(response) => response,
        Err(ClientError::Connection(_)) => {
            return IntegrationValidationResult::failure("Could not reach Discord. Please try again.");
        }
        Err(error) => return IntegrationValidationResult::failure(error.to_string()),
    };

    let body = json_body(&response);
    if response.status() == 401 {
        return IntegrationValidationResult::failure("Invalid bot token. Please double-check and try again.");
    }
    if response.status() == 429 {
        let retry_after = scalar(&body["retry_after"]).unwrap_or_else(|| "?".to_owned());

        return IntegrationValidationResult::failure(format!(
            "Rate limited by Discord. Retry in {retry_after} seconds."
        ));
    }
    if !response.successful() {
        let message = body["message"].as_str().unwrap_or("Unknown error");

        return IntegrationValidationResult::failure(format!("Discord API error: {message}"));
    }

    let username = scalar(&body["username"]).filter(|username| !is_empty_php(username));
    let Some(username) = username else {
        return IntegrationValidationResult::failure("Unexpected response from Discord.");
    };
    if !truthy(&body["bot"]) {
        return IntegrationValidationResult::failure("This token does not belong to a bot account.");
    }

    IntegrationValidationResult::success(Some(username), None)
}

async fn check_slack(token: &str) -> IntegrationValidationResult {
    let response = match client::get(format!("{SLACK_API}/auth.test"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .header("Authorization", format!("Bearer {token}"))
        .await
    {
        Ok(response) => response,
        Err(ClientError::Connection(_)) => {
            return IntegrationValidationResult::failure("Could not reach Slack. Please try again.");
        }
        Err(error) => return IntegrationValidationResult::failure(error.to_string()),
    };
    if !response.successful() {
        return IntegrationValidationResult::failure("Could not reach Slack. Please try again.");
    }

    let body = json_body(&response);
    if !truthy(&body["ok"]) {
        let error = scalar(&body["error"]).unwrap_or_else(|| "unknown_error".to_owned());

        return IntegrationValidationResult::failure(match error.as_str() {
            "invalid_auth" | "not_authed" => "Invalid bot token. Please double-check and try again.".to_owned(),
            "token_revoked" => "This token has been revoked. Please generate a new one.".to_owned(),
            _ => format!("Slack API error: {error}"),
        });
    }

    let bot_name = [&body["bot_id"], &body["user"]]
        .into_iter()
        .find(|value| !value.is_null())
        .and_then(scalar)
        .filter(|name| !is_empty_php(name));
    match bot_name {
        Some(bot_name) => IntegrationValidationResult::success(Some(bot_name), None),
        None => IntegrationValidationResult::failure("Unexpected response from Slack."),
    }
}

async fn check_telegram(token: &str) -> IntegrationValidationResult {
    let response = match client::get(format!("{TELEGRAM_API}{token}/getMe"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .await
    {
        Ok(response) => response,
        Err(ClientError::Connection(_)) => {
            return IntegrationValidationResult::failure("Could not reach Telegram. Please try again.");
        }
        Err(error) => return IntegrationValidationResult::failure(error.to_string()),
    };

    if response.status() == 401 {
        return IntegrationValidationResult::failure("Invalid bot token. Please double-check and try again.");
    }
    if response.status() == 429 {
        let retry_after = response.header("Retry-After").unwrap_or_default();

        return IntegrationValidationResult::failure(format!(
            "Rate limited by Telegram. Retry in {retry_after} seconds."
        ));
    }

    let body = json_body(&response);
    if !response.successful() {
        let description = body["description"].as_str().unwrap_or("Unknown error");

        return IntegrationValidationResult::failure(format!("Telegram API error: {description}"));
    }

    let username = scalar(&body["result"]["username"]).filter(|username| !is_empty_php(username));
    match username {
        Some(username) if truthy(&body["ok"]) => IntegrationValidationResult::success(Some(username), None),
        _ => IntegrationValidationResult::failure("Unexpected response from Telegram."),
    }
}

async fn discord_channels(token: &str) -> laravel::Result<DetectedChats> {
    let guilds_response = client::get(format!("{DISCORD_API}/users/@me/guilds"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .header("Authorization", format!("Bot {token}"))
        .await?;
    if !guilds_response.successful() {
        return Ok(DetectedChats::failed(format!(
            "Failed to list servers (HTTP {}). Make sure the bot has been added to a server.",
            guilds_response.status().as_u16()
        )));
    }

    let guilds = json_body(&guilds_response);
    let guilds = guilds.as_array().cloned().unwrap_or_default();
    if guilds.is_empty() {
        return Ok(DetectedChats::failed(
            "The bot is not in any server. Invite it to a server first.",
        ));
    }

    let mut channels = Vec::new();
    for guild in &guilds {
        let guild_id = scalar(&guild["id"]).unwrap_or_default();
        let channels_response = client::get(format!("{DISCORD_API}/guilds/{guild_id}/channels"))
            .timeout(TIMEOUT_SECONDS.seconds())
            .header("Authorization", format!("Bot {token}"))
            .await?;
        if !channels_response.successful() {
            continue;
        }

        let guild_name = scalar(&guild["name"]).unwrap_or_default();
        for channel in json_body(&channels_response).as_array().into_iter().flatten() {
            if channel["type"].as_i64() == Some(0) {
                channels.push(Chat {
                    id: scalar(&channel["id"]).unwrap_or_default(),
                    name: format!("#{} ({guild_name})", scalar(&channel["name"]).unwrap_or_default()),
                });
            }
        }
    }

    if channels.is_empty() {
        return Ok(DetectedChats::failed("No text channels found in the bot's servers."));
    }

    Ok(DetectedChats::channels(channels))
}

async fn slack_channels(token: &str) -> laravel::Result<DetectedChats> {
    let mut channels = list_slack_channels(token, "public_channel,private_channel").await?;
    if channels.is_none() {
        channels = list_slack_channels(token, "public_channel").await?;
    }

    Ok(match channels {
        None => DetectedChats::failed("Failed to list channels. Make sure the bot has the channels:read scope."),
        Some(channels) if channels.is_empty() => {
            DetectedChats::failed("No channels found. Invite the bot to a channel first using /invite @botname.")
        }
        Some(channels) => DetectedChats::channels(channels),
    })
}

async fn list_slack_channels(token: &str, types: &str) -> laravel::Result<Option<Vec<Chat>>> {
    let mut channels = Vec::new();
    let mut cursor: Option<String> = None;

    loop {
        let mut params = vec![
            ("types", types.to_owned()),
            ("exclude_archived", "true".to_owned()),
            ("limit", "200".to_owned()),
        ];
        if let Some(cursor) = &cursor {
            params.push(("cursor", cursor.clone()));
        }

        let response = client::get(format!("{SLACK_API}/conversations.list"))
            .timeout(TIMEOUT_SECONDS.seconds())
            .header("Authorization", format!("Bearer {token}"))
            .query(params)
            .await?;
        let data = json_body(&response);
        if !truthy(&data["ok"]) {
            return Ok(None);
        }

        for channel in data["channels"].as_array().into_iter().flatten() {
            if truthy(&channel["is_member"]) {
                let prefix = if truthy(&channel["is_private"]) { "🔒 " } else { "#" };
                channels.push(Chat {
                    id: scalar(&channel["id"]).unwrap_or_default(),
                    name: format!("{prefix}{}", scalar(&channel["name"]).unwrap_or_default()),
                });
            }
        }

        cursor = scalar(&data["response_metadata"]["next_cursor"]).filter(|cursor| !is_empty_php(cursor));
        if cursor.is_none() {
            return Ok(Some(channels));
        }
    }
}

async fn telegram_chat(token: &str) -> laravel::Result<DetectedChats> {
    let mut data = json_body(&telegram_updates(token).await?);

    if has_active_webhook_conflict(&data) {
        let delete_response = client::post(format!("{TELEGRAM_API}{token}/deleteWebhook"))
            .timeout(TIMEOUT_SECONDS.seconds())
            .json(json!({ "drop_pending_updates": false }))
            .await?;
        let delete_data = json_body(&delete_response);
        if !truthy(&delete_data["ok"]) {
            return Ok(DetectedChats::failed(string_or(
                &delete_data["description"],
                "Failed to delete Telegram webhook",
            )));
        }

        data = json_body(&telegram_updates(token).await?);
    }

    if !truthy(&data["ok"]) {
        return Ok(DetectedChats::failed(string_or(
            &data["description"],
            "Failed to get updates",
        )));
    }

    for update in data["result"].as_array().into_iter().flatten() {
        let chat = &update["message"]["chat"];
        if !chat.is_null() {
            let name = [&chat["first_name"], &chat["title"]]
                .into_iter()
                .find(|value| !value.is_null())
                .and_then(scalar)
                .unwrap_or_else(|| "Unknown".to_owned());

            return Ok(DetectedChats::chat(scalar(&chat["id"]).unwrap_or_default(), name));
        }
    }

    Ok(DetectedChats::failed(
        "No messages found. Make sure you sent a message to the bot.",
    ))
}

async fn telegram_updates(token: &str) -> laravel::Result<Response> {
    Ok(client::get(format!("{TELEGRAM_API}{token}/getUpdates"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .query([("limit", "10"), ("allowed_updates", r#"["message"]"#)])
        .await?)
}

fn has_active_webhook_conflict(data: &Value) -> bool {
    data["error_code"].as_i64() == Some(409)
        && data["description"]
            .as_str()
            .unwrap_or_default()
            .contains("can't use getUpdates method while webhook is active")
}

fn json_body(response: &Response) -> Value {
    response.json().unwrap_or(Value::Null)
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(true) => Some("1".to_owned()),
        Value::Bool(false) => Some(String::new()),
        _ => None,
    }
}

fn string_or(value: &Value, fallback: &str) -> String {
    match value {
        Value::Null => fallback.to_owned(),
        other => scalar(other).unwrap_or_else(|| other.to_string()),
    }
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !is_empty_php(text),
        Value::Array(items) => !items.is_empty(),
        Value::Object(items) => !items.is_empty(),
    }
}

fn is_empty_php(value: &str) -> bool {
    value.is_empty() || value == "0"
}
