// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client::PendingRequest;
use laravel::http::client::reqwest::Url;
use serde_json::{Map, Value};

use super::values::{decode_vault_id, encode_vault_id, field_type, secret_value};
use super::{Vault, VaultField, VaultItem};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::HashicorpVaultConfig;
use crate::proprietary::services::integration::http;

const DEFAULT_MOUNT: &str = "secret";
const MAX_LISTED_SECRETS: usize = 200;
const MAX_DEPTH: usize = 5;

pub async fn validate_credentials(config: &HashicorpVaultConfig) -> IntegrationValidationResult {
    let server_url = config.server_url();
    if is_empty(&server_url) || is_empty(&config.token()) {
        return IntegrationValidationResult::failure("Server URL and token are required.");
    }

    let scheme = Url::parse(&server_url).ok().map(|url| url.scheme().to_owned());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return IntegrationValidationResult::failure("Server URL must use http or https.");
    }

    let response = match client(config).await {
        Ok(client) => client
            .get("/auth/token/lookup-self")
            .await
            .map_err(laravel::Error::from),
        Err(error) => Err(error),
    };

    match response {
        Ok(response) if response.successful() => IntegrationValidationResult::success(None, None),
        Ok(_) => IntegrationValidationResult::failure("Invalid Vault token or server unreachable."),
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

pub fn list_vaults(config: &HashicorpVaultConfig) -> Vec<Vault> {
    let mount = mount(config);

    vec![Vault {
        id: encode_vault_id(&mount),
        name: mount,
    }]
}

pub async fn list_items(config: &HashicorpVaultConfig, vault_id: &str) -> laravel::Result<Vec<VaultItem>> {
    let mount = decode_vault_id(vault_id);
    let mut paths = Vec::new();
    collect_secret_paths(config, &mount, String::new(), &mut paths, 0).await?;

    Ok(paths
        .into_iter()
        .map(|path| VaultItem {
            id: encode_vault_id(&path),
            title: path,
            category: "KV v2".to_owned(),
        })
        .collect())
}

pub async fn list_item_fields(
    config: &HashicorpVaultConfig,
    vault_id: &str,
    item_id: &str,
) -> laravel::Result<Vec<VaultField>> {
    let data = read_secret_data(config, &decode_vault_id(vault_id), &decode_vault_id(item_id)).await?;

    Ok(data
        .iter()
        .map(|(key, value)| VaultField::new(key, key, field_type(Some(value))))
        .collect())
}

pub async fn get_secret(
    config: &HashicorpVaultConfig,
    vault_id: &str,
    item_id: &str,
    field_label: &str,
    raw: bool,
) -> laravel::Result<Option<String>> {
    let data = read_secret_data(config, &decode_vault_id(vault_id), &decode_vault_id(item_id)).await?;

    Ok(data.get(field_label).and_then(|value| secret_value(value, raw)))
}

async fn client(config: &HashicorpVaultConfig) -> laravel::Result<PendingRequest> {
    let server_url = config.server_url();
    let mut client = http::for_url(&server_url)
        .await?
        .token(config.token())
        .accept_json()
        .base_url(format!("{}/v1", server_url.trim_end_matches('/')));

    let namespace = config.namespace();
    if !is_empty(&namespace) {
        client = client.header("X-Vault-Namespace", namespace);
    }

    Ok(client)
}

fn mount(config: &HashicorpVaultConfig) -> String {
    let mount = config.mount();
    let mount = if mount.is_empty() {
        DEFAULT_MOUNT.to_owned()
    } else {
        mount
    };

    mount.trim_matches('/').to_owned()
}

async fn collect_secret_paths(
    config: &HashicorpVaultConfig,
    mount: &str,
    prefix: String,
    paths: &mut Vec<String>,
    depth: usize,
) -> laravel::Result<()> {
    if paths.len() >= MAX_LISTED_SECRETS || depth > MAX_DEPTH {
        return Ok(());
    }

    let response = client(config)
        .await?
        .get(vault_api_path(mount, "metadata", &prefix))
        .query([("list", "true")])
        .await?;
    if !response.successful() {
        return Ok(());
    }

    let body: Value = response.json().unwrap_or(Value::Null);
    let keys: Vec<String> = match &body["data"]["keys"] {
        Value::Array(keys) => keys.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Value::Object(keys) => keys.values().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    };

    for key in keys {
        let path = format!("{prefix}{key}");
        if key.ends_with('/') {
            let nested = format!("{}/", path.trim_end_matches('/'));
            Box::pin(collect_secret_paths(config, mount, nested, paths, depth + 1)).await?;
            continue;
        }

        paths.push(path);
        if paths.len() >= MAX_LISTED_SECRETS {
            return Ok(());
        }
    }

    Ok(())
}

async fn read_secret_data(
    config: &HashicorpVaultConfig,
    mount: &str,
    path: &str,
) -> laravel::Result<Map<String, Value>> {
    let response = client(config).await?.get(vault_api_path(mount, "data", path)).await?;
    if !response.successful() {
        return Ok(Map::new());
    }

    let body: Value = response.json().unwrap_or(Value::Null);
    match &body["data"]["data"] {
        Value::Object(data) if !is_list(data) => Ok(data.clone()),
        _ => Ok(Map::new()),
    }
}

fn vault_api_path(mount: &str, section: &str, path: &str) -> String {
    let encoded: Vec<String> = path
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| urlencoding::encode(segment).into_owned())
        .collect();
    let encoded = encoded.join("/");
    let mount = urlencoding::encode(mount);

    if encoded.is_empty() {
        format!("/{mount}/{section}")
    } else {
        format!("/{mount}/{section}/{encoded}")
    }
}

fn is_list(map: &Map<String, Value>) -> bool {
    map.keys().enumerate().all(|(index, key)| *key == index.to_string())
}

fn is_empty(value: &str) -> bool {
    value.is_empty() || value == "0"
}
