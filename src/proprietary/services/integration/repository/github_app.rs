// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client;
use serde_json::{Map, Value, json};

use super::github::app_jwt;
use crate::proprietary::dto::integration::GithubRepositoryConfig;

/// The manifest that GitHub turns into a private app when the user submits it.
pub fn build_manifest(webhook_id: &str) -> Value {
    let (app_url, app_name) = app_settings();
    let mut suffix = [0_u8; 3];
    getrandom::fill(&mut suffix).expect("the operating system's random source is available");

    json!({
        "name": format!("{app_name}-{}", hex::encode(suffix)),
        "url": app_url,
        "hook_attributes": {
            "url": webhook_url(webhook_id),
        },
        "redirect_url": format!("{app_url}/integrations/github/callback"),
        "callback_urls": [
            format!("{app_url}/integrations/github/callback"),
        ],
        "public": false,
        "default_permissions": {
            "contents": "read",
        },
        "default_events": ["push"],
    })
}

/// Exchange the temporary manifest code for GitHub App credentials.
pub async fn exchange_code(code: &str) -> laravel::Result<Map<String, Value>> {
    let response = client::post(format!("https://api.github.com/app-manifests/{code}/conversions"))
        .header("Accept", "application/vnd.github+json")
        .body("", "application/json")
        .await?;

    if !response.successful() {
        return Err(laravel::Error::msg(format!(
            "Failed to create GitHub App: {}",
            response.text()
        )));
    }

    match response.json::<Value>() {
        Ok(Value::Object(data)) => Ok(data),
        Ok(Value::Array(items)) => Ok(items
            .into_iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect()),
        _ => Err(laravel::Error::msg("GitHub returned an invalid app manifest response.")),
    }
}

pub fn extract_config(data: &Map<String, Value>) -> laravel::Result<GithubRepositoryConfig> {
    let app_id = match data.get("id") {
        Some(id @ Value::String(_)) => id.clone(),
        Some(id @ Value::Number(number)) if number.is_i64() || number.is_u64() => id.clone(),
        _ => return Err(laravel::Error::msg("GitHub returned invalid app credentials.")),
    };
    let Some(pem) = data.get("pem").and_then(Value::as_str) else {
        return Err(laravel::Error::msg("GitHub returned invalid app credentials."));
    };
    let string = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let slug = data
        .get("slug")
        .and_then(Value::as_str)
        .or_else(|| data.get("name").and_then(Value::as_str))
        .unwrap_or_default();

    Ok(GithubRepositoryConfig::from_array(json!({
        "app_id": app_id,
        "slug": slug,
        "pem": pem,
        "client_id": string("client_id"),
        "client_secret": string("client_secret"),
        "webhook_secret": string("webhook_secret"),
    })))
}

/// Point the app's webhook at this integration and send installs back to its setup page.
pub async fn configure_setup_url(
    config: &GithubRepositoryConfig,
    integration_id: &str,
    webhook_id: &str,
) -> laravel::Result<()> {
    let (app_url, _) = app_settings();
    let jwt = app_jwt(
        &config.app_id().map(|id| id.to_string()).unwrap_or_default(),
        &config.pem(),
    )?;

    client::patch("https://api.github.com/app/hook/config")
        .header("Authorization", format!("Bearer {jwt}"))
        .header("Accept", "application/vnd.github+json")
        .json(json!({
            "url": webhook_url(webhook_id),
            "content_type": "json",
        }))
        .await?;

    client::patch("https://api.github.com/app")
        .header("Authorization", format!("Bearer {jwt}"))
        .header("Accept", "application/vnd.github+json")
        .json(json!({
            "setup_url": format!("{app_url}/integrations/github/setup?integration_id={integration_id}"),
            "setup_on_update": true,
        }))
        .await?;

    Ok(())
}

pub fn install_url(slug: &str) -> String {
    format!("https://github.com/apps/{slug}/installations/new")
}

fn webhook_url(webhook_id: &str) -> String {
    let (app_url, _) = app_settings();

    format!("{app_url}/api/webhooks/github/{webhook_id}")
}

fn app_settings() -> (String, String) {
    let config = laravel::config();

    (config.app.url.trim_end_matches('/').to_owned(), config.app.name.clone())
}
