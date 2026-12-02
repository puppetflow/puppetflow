// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

mod aws;
mod azure;
mod hashicorp;
mod onepassword;
pub mod values;

use serde::Serialize;

use crate::dto::integration::IntegrationValidationResult;
use crate::models::{Integration, UserVariable};
use crate::proprietary::dto::integration::VaultConfig;
use crate::proprietary::enums::IntegrationVaultProviderEnum;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Vault {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VaultItem {
    pub id: String,
    pub title: String,
    pub category: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VaultField {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
}

impl VaultField {
    fn new(id: impl Into<String>, label: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: kind.into(),
        }
    }
}

/// Validates a vault integration's config: the server URL check first, then the credentials.
pub async fn validate(config: &VaultConfig) -> IntegrationValidationResult {
    if let VaultConfig::OnePassword(config) = config {
        let url_check = onepassword::check_url(&config.server_url()).await;
        if !url_check.valid {
            return url_check;
        }
    }

    validate_credentials(config).await
}

pub async fn validate_credentials(config: &VaultConfig) -> IntegrationValidationResult {
    match config {
        VaultConfig::OnePassword(config) => onepassword::validate_credentials(config).await,
        VaultConfig::Hashicorp(config) => hashicorp::validate_credentials(config).await,
        VaultConfig::AwsSecretsManager(config) => aws::validate_credentials(config).await,
        VaultConfig::AzureKeyVault(config) => azure::validate_credentials(config).await,
    }
}

pub async fn list_vaults(config: &VaultConfig) -> laravel::Result<Vec<Vault>> {
    match config {
        VaultConfig::OnePassword(config) => onepassword::list_vaults(config).await,
        VaultConfig::Hashicorp(config) => Ok(hashicorp::list_vaults(config)),
        VaultConfig::AwsSecretsManager(config) => Ok(aws::list_vaults(config)),
        VaultConfig::AzureKeyVault(config) => azure::list_vaults(config),
    }
}

pub async fn list_items(config: &VaultConfig, vault_id: &str) -> laravel::Result<Vec<VaultItem>> {
    match config {
        VaultConfig::OnePassword(config) => onepassword::list_items(config, vault_id).await,
        VaultConfig::Hashicorp(config) => hashicorp::list_items(config, vault_id).await,
        VaultConfig::AwsSecretsManager(config) => aws::list_items(config).await,
        VaultConfig::AzureKeyVault(config) => azure::list_items(config).await,
    }
}

pub async fn list_item_fields(config: &VaultConfig, vault_id: &str, item_id: &str) -> laravel::Result<Vec<VaultField>> {
    match config {
        VaultConfig::OnePassword(config) => onepassword::list_item_fields(config, vault_id, item_id).await,
        VaultConfig::Hashicorp(config) => hashicorp::list_item_fields(config, vault_id, item_id).await,
        VaultConfig::AwsSecretsManager(config) => Ok(aws::list_item_fields(config, item_id).await),
        VaultConfig::AzureKeyVault(config) => azure::list_item_fields(config, item_id).await,
    }
}

/// Reads one secret field. OTP seeds resolve to their current code unless `raw` is set.
pub async fn get_secret(
    config: &VaultConfig,
    vault_id: &str,
    item_id: &str,
    field_label: &str,
    raw: bool,
) -> laravel::Result<Option<String>> {
    match config {
        VaultConfig::OnePassword(config) => onepassword::get_secret(config, vault_id, item_id, field_label, raw).await,
        VaultConfig::Hashicorp(config) => hashicorp::get_secret(config, vault_id, item_id, field_label, raw).await,
        VaultConfig::AwsSecretsManager(config) => Ok(aws::get_secret(config, item_id, field_label, raw).await),
        VaultConfig::AzureKeyVault(config) => azure::get_secret(config, item_id, field_label, raw).await,
    }
}

/// Deletes the variables that read their value from a vault integration that is going away.
pub async fn cleanup(integration: &Integration) -> laravel::Result<()> {
    UserVariable::query()
        .filter(UserVariable::vault_integration_id.eq(integration.id.as_str()))
        .delete()
        .await?;

    Ok(())
}

impl Integration {
    pub fn vault_provider(&self) -> laravel::Result<IntegrationVaultProviderEnum> {
        self.provider
            .parse()
            .map_err(|error: crate::enums::UnknownCase| laravel::Error::msg(error.to_string()))
    }

    pub fn vault_config(&self) -> laravel::Result<VaultConfig> {
        Ok(VaultConfig::hydrate(
            self.vault_provider()?,
            self.config.as_deref().cloned(),
        ))
    }
}
