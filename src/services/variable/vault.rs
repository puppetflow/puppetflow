// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;
use std::sync::LazyLock;

use laravel::validation::InvalidInput;
use regex::Regex;

use crate::enums::IntegrationCategoryEnum;
use crate::models::Integration;
use crate::proprietary::dto::integration::VaultConfig;
use crate::proprietary::enums::IntegrationVaultProviderEnum;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::vault;

static REFERENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z0-9_]+)://(.+)/(.+)/(.+)$").expect("valid vault reference pattern"));

/// The vault field a `vault` variable reads, stored as its value in the
/// `provider://vault/item/field` form.
#[derive(Clone, Debug)]
pub struct VaultReference {
    pub integration_id: String,
    pub provider: String,
    pub vault_id: String,
    pub item_id: String,
    pub field_label: String,
}

/// The vault fields of a variable request, as validated.
#[derive(Clone, Copy, Debug, Default)]
pub struct VaultFields<'a> {
    pub integration_id: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub vault_id: Option<&'a str>,
    pub item_id: Option<&'a str>,
    pub field_label: Option<&'a str>,
}

impl VaultReference {
    pub fn from_validated(fields: VaultFields<'_>, fallback_integration_id: Option<&str>) -> laravel::Result<Self> {
        Ok(Self {
            integration_id: required(
                fields.integration_id.or(fallback_integration_id),
                "vault_integration_id",
                "A vault integration must be selected.",
            )?,
            provider: required(fields.provider, "vault_provider", "A vault provider is required.")?,
            vault_id: required(fields.vault_id, "vault_vault_id", "A vault must be selected.")?,
            item_id: required(fields.item_id, "vault_item_id", "A vault item must be selected.")?,
            field_label: required(
                fields.field_label,
                "vault_field_label",
                "A vault field must be selected.",
            )?,
        })
    }

    pub fn to_reference(&self) -> String {
        format!(
            "{}://{}/{}/{}",
            self.provider,
            urlencoding::encode(&self.vault_id),
            urlencoding::encode(&self.item_id),
            urlencoding::encode(&self.field_label),
        )
    }
}

fn required(value: Option<&str>, field: &str, message: &str) -> laravel::Result<String> {
    match value {
        Some(value) if !value.is_empty() => Ok(value.to_owned()),
        _ => Err(InvalidInput::new().with(field, message).into()),
    }
}

/// Vault variables usually share one integration, so lookups (misses included) are memoized for
/// the duration of one resolution.
#[derive(Default)]
pub(super) struct VaultSecrets {
    integrations: HashMap<String, Option<Integration>>,
}

impl VaultSecrets {
    pub(super) async fn fetch(
        &mut self,
        reference: &str,
        workspace_id: &str,
        integration_id: Option<&str>,
        raw: bool,
    ) -> laravel::Result<Option<String>> {
        if !feature_flags::enabled("vaults_enabled").await? {
            return Ok(None);
        }

        let Some(captures) = REFERENCE.captures(reference) else {
            return Ok(None);
        };
        let provider_name = &captures[1];
        let vault_id = raw_url_decode(&captures[2]);
        let item_id = raw_url_decode(&captures[3]);
        let field_label = raw_url_decode(&captures[4]);

        let Some(provider) = IntegrationVaultProviderEnum::try_from_value(provider_name) else {
            tracing::warn!(workspace_id, "Unknown vault provider: {provider_name}");
            return Ok(None);
        };

        let integration_id = integration_id.filter(|id| !id.is_empty());
        let cache_key = match integration_id {
            Some(id) => format!("id:{id}:{workspace_id}"),
            None => format!("provider:{provider_name}:{workspace_id}"),
        };
        if !self.integrations.contains_key(&cache_key) {
            let integration = find_integration(workspace_id, integration_id, provider_name).await?;
            self.integrations.insert(cache_key.clone(), integration);
        }
        let Some(integration) = self.integrations.get(&cache_key).and_then(Option::as_ref) else {
            tracing::warn!(
                workspace_id,
                "No active vault integration for provider: {provider_name}"
            );
            return Ok(None);
        };

        let config = VaultConfig::hydrate(provider, integration.config.as_deref().cloned());
        match vault::get_secret(&config, &vault_id, &item_id, &field_label, raw).await {
            Ok(secret) => Ok(secret),
            Err(error) => {
                tracing::warn!(
                    provider = provider.value(),
                    workspace_id,
                    "Failed to resolve vault secret: {error}"
                );
                Ok(None)
            }
        }
    }
}

async fn find_integration(
    workspace_id: &str,
    integration_id: Option<&str>,
    provider: &str,
) -> laravel::Result<Option<Integration>> {
    let query = Integration::query()
        .filter(Integration::workspace_id.eq(workspace_id))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false));

    match integration_id {
        Some(id) => query.filter(Integration::id.eq(id)).first().await,
        None => {
            query
                .filter(Integration::provider.eq(provider))
                .filter(Integration::category.eq(IntegrationCategoryEnum::Vault))
                .first()
                .await
        }
    }
}

fn raw_url_decode(value: &str) -> String {
    String::from_utf8_lossy(&urlencoding::decode_binary(value.as_bytes())).into_owned()
}
