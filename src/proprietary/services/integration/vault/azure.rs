// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client::reqwest::Url;
use laravel::http::client::{self, PendingRequest};
use serde_json::Value;

use super::values::{decode_vault_id, encode_vault_id, secret_value};
use super::{Vault, VaultField, VaultItem};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::AzureKeyVaultConfig;
use crate::proprietary::services::integration::http;
use crate::services::security::public_http_target_guard;

const API_VERSION: &str = "7.4";
const TRUSTED_SUFFIXES: [&str; 3] = [".vault.azure.net", ".vault.azure.cn", ".vault.usgovcloudapi.net"];

pub async fn validate_credentials(config: &AzureKeyVaultConfig) -> IntegrationValidationResult {
    if is_empty(&config.vault_url())
        || is_empty(&config.tenant_id())
        || is_empty(&config.client_id())
        || is_empty(&config.client_secret())
    {
        return IntegrationValidationResult::failure("Vault URL, tenant ID, client ID and client secret are required.");
    }

    if Url::parse(&config.vault_url())
        .ok()
        .map(|url| url.scheme().to_owned())
        .as_deref()
        != Some("https")
    {
        return IntegrationValidationResult::failure("Vault URL must use https.");
    }

    let response = match client(config).await {
        Ok(client) => client
            .get("/secrets")
            .query([("api-version", API_VERSION), ("maxresults", "1")])
            .await
            .map_err(laravel::Error::from),
        Err(error) => Err(error),
    };

    match response {
        Ok(response) if response.successful() => IntegrationValidationResult::success(None, None),
        Ok(response) => {
            let body: Value = response.json().unwrap_or(Value::Null);

            IntegrationValidationResult::failure(
                body["error"]["message"]
                    .as_str()
                    .unwrap_or("Invalid Azure Key Vault credentials."),
            )
        }
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

pub fn list_vaults(config: &AzureKeyVaultConfig) -> laravel::Result<Vec<Vault>> {
    let vault_url = vault_url(config)?;
    let name = Url::parse(&vault_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| vault_url.clone());

    Ok(vec![Vault {
        id: "default".to_owned(),
        name,
    }])
}

pub async fn list_items(config: &AzureKeyVaultConfig) -> laravel::Result<Vec<VaultItem>> {
    let mut items = Vec::new();
    let mut next_url = Some("/secrets".to_owned());

    while let Some(url) = next_url.take() {
        let absolute = url.starts_with("http");
        if absolute && !is_same_vault_host(config, &url)? {
            break;
        }

        let response = if absolute {
            client::get(url)
                .token(access_token(config).await?)
                .accept_json()
                .await?
        } else {
            client(config)
                .await?
                .get(url)
                .query([("api-version", API_VERSION)])
                .await?
        };
        if !response.successful() {
            break;
        }

        let body: Value = response.json().unwrap_or(Value::Null);
        let secrets: Vec<&Value> = match &body["value"] {
            Value::Array(secrets) => secrets.iter().collect(),
            Value::Object(secrets) => secrets.values().collect(),
            _ => Vec::new(),
        };
        for secret in secrets.into_iter().filter(|secret| secret.is_object()) {
            let Some(name) = secret_name_from_id(secret["id"].as_str().unwrap_or_default()) else {
                continue;
            };
            items.push(VaultItem {
                id: encode_vault_id(&name),
                title: name,
                category: "Secret".to_owned(),
            });
        }

        next_url = body["nextLink"]
            .as_str()
            .filter(|link| !link.is_empty())
            .map(str::to_owned);
    }

    Ok(items)
}

pub async fn list_item_fields(config: &AzureKeyVaultConfig, item_id: &str) -> laravel::Result<Vec<VaultField>> {
    let secret_name = urlencoding::encode(&decode_vault_id(item_id)).into_owned();
    let mut fields = vec![VaultField::new("latest", "latest", "STRING")];

    let response = client(config)
        .await?
        .get(format!("/secrets/{secret_name}/versions"))
        .query([("api-version", API_VERSION)])
        .await?;
    if !response.successful() {
        return Ok(fields);
    }

    let body: Value = response.json().unwrap_or(Value::Null);
    let versions: Vec<&Value> = match &body["value"] {
        Value::Array(versions) => versions.iter().collect(),
        Value::Object(versions) => versions.values().collect(),
        _ => Vec::new(),
    };
    for version in versions.into_iter().filter(|version| version.is_object()) {
        let id = version["id"].as_str().unwrap_or_default();
        let path = Url::parse(id).map(|url| url.path().to_owned()).unwrap_or_default();
        let version_id = path.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        if version_id.is_empty() || version_id == "0" {
            continue;
        }

        fields.push(VaultField::new(version_id, version_id, "STRING"));
    }

    Ok(fields)
}

pub async fn get_secret(
    config: &AzureKeyVaultConfig,
    item_id: &str,
    field_label: &str,
    raw: bool,
) -> laravel::Result<Option<String>> {
    let secret_name = urlencoding::encode(&decode_vault_id(item_id)).into_owned();
    let path = if field_label == "latest" {
        format!("/secrets/{secret_name}")
    } else {
        format!("/secrets/{secret_name}/{}", urlencoding::encode(field_label))
    };

    let response = client(config)
        .await?
        .get(path)
        .query([("api-version", API_VERSION)])
        .await?;
    if !response.successful() {
        return Ok(None);
    }

    let body: Value = response.json().unwrap_or(Value::Null);

    Ok(secret_value(&body["value"], raw))
}

async fn client(config: &AzureKeyVaultConfig) -> laravel::Result<PendingRequest> {
    let vault_url = vault_url(config)?;
    let token = access_token(config).await?;
    let target = public_http_target_guard::request_options(&vault_url, false, false)
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(http::pinned(target).token(token).accept_json().base_url(vault_url))
}

async fn access_token(config: &AzureKeyVaultConfig) -> laravel::Result<String> {
    let tenant_id = config.tenant_id();
    let response = client::post(format!(
        "https://login.microsoftonline.com/{tenant_id}/oauth2/v2.0/token"
    ))
    .form([
        ("client_id", config.client_id()),
        ("client_secret", config.client_secret()),
        ("grant_type", "client_credentials".to_owned()),
        ("scope", "https://vault.azure.net/.default".to_owned()),
    ])
    .await?;
    let body: Value = response.json().unwrap_or(Value::Null);

    if !response.successful() {
        return Err(laravel::Error::msg(
            body["error_description"]
                .as_str()
                .unwrap_or("Unable to obtain Azure access token.")
                .to_owned(),
        ));
    }

    match body["access_token"].as_str() {
        Some(token) if !token.is_empty() => Ok(token.to_owned()),
        _ => Err(laravel::Error::msg("Azure returned an invalid access token.")),
    }
}

fn vault_url(config: &AzureKeyVaultConfig) -> laravel::Result<String> {
    let url = config.vault_url().trim_end_matches('/').to_owned();
    let host = Url::parse(&url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_lowercase))
        .unwrap_or_default();

    if !TRUSTED_SUFFIXES.iter().any(|suffix| host.ends_with(suffix)) {
        return Err(laravel::Error::msg("Azure Key Vault URL hostname is not trusted."));
    }

    Ok(url)
}

fn is_same_vault_host(config: &AzureKeyVaultConfig, url: &str) -> laravel::Result<bool> {
    let vault_host = Url::parse(&vault_url(config)?)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned));
    let url_host = Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_owned));

    Ok(matches!((vault_host, url_host), (Some(vault), Some(other)) if vault.eq_ignore_ascii_case(&other)))
}

fn secret_name_from_id(id: &str) -> Option<String> {
    let path = Url::parse(id).map(|url| url.path().to_owned()).unwrap_or_default();
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();

    (parts.len() >= 2 && parts[0] == "secrets")
        .then(|| parts[1].to_owned())
        .filter(|name| !name.is_empty() && name != "0")
}

fn is_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}
