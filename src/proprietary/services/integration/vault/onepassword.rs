// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client::PendingRequest;
use laravel::http::client::reqwest::Url;
use laravel::prelude::*;
use serde_json::Value;

use super::values::compute_totp_from_seed;
use super::{Vault, VaultField, VaultItem};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::OnePasswordVaultConfig;
use crate::proprietary::services::integration::http;

pub async fn check_url(url: &str) -> IntegrationValidationResult {
    if url.is_empty() {
        tracing::error!("Server URL is required.");

        return IntegrationValidationResult::failure("Server URL is required.");
    }

    let Some(parsed) = Url::parse(url).ok().filter(|parsed| parsed.host_str().is_some()) else {
        tracing::error!("Invalid URL format.");

        return IntegrationValidationResult::failure("Invalid URL format.");
    };

    if !matches!(parsed.scheme(), "http" | "https") {
        tracing::error!("URL must use http or https.");

        return IntegrationValidationResult::failure("URL must use http or https.");
    }

    let response = match http::for_url(url).await {
        Ok(request) => request
            .get(format!("{}/heartbeat", url.trim_end_matches('/')))
            .timeout(5.seconds())
            .await
            .map_err(laravel::Error::from),
        Err(error) => Err(error),
    };

    match response {
        Ok(response) if response.successful() => IntegrationValidationResult::success(None, None),
        Ok(response) => {
            let status = response.status().as_u16();
            tracing::error!("Server returned HTTP {status}.");

            IntegrationValidationResult::failure(format!("Server returned HTTP {status}."))
        }
        Err(_) => {
            tracing::error!("Vault server heartbeat failed.");

            IntegrationValidationResult::failure("Server unreachable.")
        }
    }
}

pub async fn validate_credentials(config: &OnePasswordVaultConfig) -> IntegrationValidationResult {
    if is_empty(&config.server_url()) || is_empty(&config.token()) {
        return IntegrationValidationResult::failure("Server URL and token are required.");
    }

    match get(config, "/vaults").await {
        Ok(response) if response.successful() => IntegrationValidationResult::success(None, None),
        Ok(_) => IntegrationValidationResult::failure("Invalid credentials or server unreachable."),
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

pub async fn list_vaults(config: &OnePasswordVaultConfig) -> laravel::Result<Vec<Vault>> {
    let vaults: Value = get(config, "/vaults").await?.json().unwrap_or(Value::Null);

    Ok(entries(&vaults)
        .filter_map(|vault| {
            Some(Vault {
                id: vault.get("id")?.as_str()?.to_owned(),
                name: vault.get("name")?.as_str()?.to_owned(),
            })
        })
        .collect())
}

pub async fn list_items(config: &OnePasswordVaultConfig, vault_id: &str) -> laravel::Result<Vec<VaultItem>> {
    let items: Value = get(config, &format!("/vaults/{vault_id}/items"))
        .await?
        .json()
        .unwrap_or(Value::Null);

    Ok(entries(&items)
        .filter_map(|item| {
            Some(VaultItem {
                id: item.get("id")?.as_str()?.to_owned(),
                title: item.get("title")?.as_str()?.to_owned(),
                category: item
                    .get("category")
                    .and_then(Value::as_str)
                    .unwrap_or("LOGIN")
                    .to_owned(),
            })
        })
        .collect())
}

pub async fn list_item_fields(
    config: &OnePasswordVaultConfig,
    vault_id: &str,
    item_id: &str,
) -> laravel::Result<Vec<VaultField>> {
    let Some(item) = item(config, vault_id, item_id).await? else {
        return Ok(Vec::new());
    };

    Ok(entries(&item["fields"])
        .filter_map(|field| {
            let id = field.get("id").and_then(Value::as_str).unwrap_or_default();
            let label = field.get("label").and_then(Value::as_str).unwrap_or(id);
            let kind = field.get("type").and_then(Value::as_str).unwrap_or("STRING");
            if label.is_empty() || id == "notesPlain" || label == "notesPlain" {
                return None;
            }

            Some(VaultField::new(id, label, kind))
        })
        .collect())
}

pub async fn get_secret(
    config: &OnePasswordVaultConfig,
    vault_id: &str,
    item_id: &str,
    field_label: &str,
    raw: bool,
) -> laravel::Result<Option<String>> {
    let Some(item) = item(config, vault_id, item_id).await? else {
        return Ok(None);
    };

    let Some(field) = entries(&item["fields"]).find(|field| {
        field.get("label").and_then(Value::as_str) == Some(field_label)
            || field.get("id").and_then(Value::as_str) == Some(field_label)
    }) else {
        return Ok(None);
    };
    let Some(value) = field.get("value").and_then(Value::as_str) else {
        return Ok(None);
    };

    let is_otp = field.get("type").and_then(Value::as_str) == Some("OTP") || value.starts_with("otpauth://");
    if !raw && !value.is_empty() && is_otp {
        return Ok(compute_totp_from_seed(value));
    }

    Ok(Some(value.to_owned()))
}

async fn item(config: &OnePasswordVaultConfig, vault_id: &str, item_id: &str) -> laravel::Result<Option<Value>> {
    let response = get(config, &format!("/vaults/{vault_id}/items/{item_id}")).await?;
    if !response.successful() {
        return Ok(None);
    }

    Ok(Some(response.json().unwrap_or(Value::Null)))
}

async fn get(config: &OnePasswordVaultConfig, path: &str) -> laravel::Result<laravel::http::client::Response> {
    Ok(client(config).await?.get(path).await?)
}

async fn client(config: &OnePasswordVaultConfig) -> laravel::Result<PendingRequest> {
    let server_url = config.server_url();

    Ok(http::for_url(&server_url)
        .await?
        .token(config.token())
        .base_url(format!("{}/v1", server_url.trim_end_matches('/'))))
}

fn entries(value: &Value) -> impl Iterator<Item = &serde_json::Map<String, Value>> {
    let values: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(items) => items.values().collect(),
        _ => Vec::new(),
    };

    values.into_iter().filter_map(Value::as_object)
}

fn is_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}
