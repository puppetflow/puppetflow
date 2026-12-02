use laravel::http::client;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::SendResult;

const DISCORD_API: &str = "https://discord.com/api/v10";
const SLACK_API: &str = "https://slack.com/api";
const TELEGRAM_API: &str = "https://api.telegram.org/bot";
const TIMEOUT_SECONDS: i64 = 10;

pub async fn send(provider: &str, token: &str, chat_id: &str, message: &str) -> SendResult {
    match provider {
        "telegram" => telegram(token, chat_id, message).await,
        "discord" => discord(token, chat_id, message).await,
        "slack" => slack(token, chat_id, message).await,
        _ => SendResult::failed("Unsupported provider"),
    }
}

async fn telegram(token: &str, chat_id: &str, message: &str) -> SendResult {
    let response = client::post(format!("{TELEGRAM_API}{token}/sendMessage"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .json(json!({ "chat_id": chat_id, "text": message, "parse_mode": "HTML" }))
        .await;

    match response {
        Ok(response) => {
            let data: Value = response.json().unwrap_or(Value::Null);
            if data["ok"].as_bool().unwrap_or(false) {
                return SendResult::sent();
            }

            SendResult::failed(text_or(&data["description"], "Send failed"))
        }
        Err(error) => {
            tracing::error!("Telegram send error: {error}");
            SendResult::failed(error.to_string())
        }
    }
}

async fn discord(token: &str, channel_id: &str, message: &str) -> SendResult {
    let response = client::post(format!("{DISCORD_API}/channels/{channel_id}/messages"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .header("Authorization", format!("Bot {token}"))
        .json(json!({ "content": message }))
        .await;

    match response {
        Ok(response) if response.successful() => SendResult::sent(),
        Ok(response) => SendResult::failed(format!("Send failed (HTTP {})", response.status().as_u16())),
        Err(error) => {
            tracing::error!("Discord send error: {error}");
            SendResult::failed(error.to_string())
        }
    }
}

async fn slack(token: &str, channel_id: &str, message: &str) -> SendResult {
    let response = client::post(format!("{SLACK_API}/chat.postMessage"))
        .timeout(TIMEOUT_SECONDS.seconds())
        .header("Authorization", format!("Bearer {token}"))
        .json(json!({ "channel": channel_id, "text": message }))
        .await;

    match response {
        Ok(response) => {
            let data: Value = response.json().unwrap_or(Value::Null);
            if data["ok"].as_bool().unwrap_or(false) {
                return SendResult::sent();
            }

            SendResult::failed(text_or(&data["error"], "Send failed"))
        }
        Err(error) => {
            tracing::error!("Slack send error: {error}");
            SendResult::failed(error.to_string())
        }
    }
}

fn text_or(value: &Value, fallback: &str) -> String {
    match value {
        Value::Null => fallback.to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}
