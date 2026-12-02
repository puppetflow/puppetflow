pub mod mailbox;
pub mod messenger;

use serde_json::{Map, Value};

use crate::enums::{IntegrationCategoryEnum, IntegrationProvider, IntegrationProviderInterface};
use crate::models::{Integration, NotificationChannel};
use crate::proprietary::services::integration::vault;
use crate::services::ai;
use crate::support::json;

/// Removes what depends on an integration that is about to be deleted.
pub async fn cleanup(integration: &Integration) -> laravel::Result<()> {
    match integration.category {
        IntegrationCategoryEnum::Ai => ai::cleanup(integration).await,
        IntegrationCategoryEnum::Vault => vault::cleanup(integration).await,
        IntegrationCategoryEnum::Messenger => {
            NotificationChannel::query()
                .filter(NotificationChannel::messenger_integration_id.eq(&integration.id))
                .delete()
                .await?;

            Ok(())
        }
        IntegrationCategoryEnum::Other => mailbox::cleanup(integration).await,
        IntegrationCategoryEnum::Repository => Ok(()),
    }
}

/// Deletes the integration after cleaning up what depends on it.
pub async fn delete(integration: Integration) -> laravel::Result<()> {
    cleanup(&integration).await?;
    integration.delete().await?;

    Ok(())
}

impl Integration {
    pub fn new_webhook_id() -> String {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).expect("the operating system's random source is available");

        hex::encode(bytes)
    }

    pub fn provider_enum(&self) -> Option<IntegrationProvider> {
        self.category.resolve_provider(&self.provider).ok()
    }

    pub fn config_map(&self) -> Map<String, Value> {
        match self.config.as_deref() {
            Some(Value::Object(config)) => config.clone(),
            _ => Map::new(),
        }
    }

    /// The stored config merged with the incoming values that aren't `null` or `""`.
    pub fn merge_config_preserving_blank(&self, incoming: Map<String, Value>) -> Map<String, Value> {
        let mut merged = self.config_map();
        for (key, value) in incoming {
            if !value.is_null() && value.as_str() != Some("") {
                merged.insert(key, value);
            }
        }

        merged
    }

    pub fn provider_status(&self) -> Option<&'static str> {
        self.provider_enum()
            .and_then(|provider| provider.resolve_status(&Value::Object(self.config_map())))
    }

    pub fn provider_external_url(&self) -> Option<String> {
        self.provider_enum()
            .and_then(|provider| provider.resolve_external_url(&Value::Object(self.config_map())))
    }

    pub fn webhook_url(&self) -> Option<String> {
        let provider = self.provider_enum()?.repository()?;
        let webhook_id = self.webhook_id.as_deref().filter(|id| !id.is_empty())?;
        let base_url = laravel::config().app.url.trim_end_matches('/').to_owned();

        Some(format!("{base_url}/api/webhooks/{provider}/{webhook_id}"))
    }

    pub fn is_readonly(&self) -> bool {
        let config = self.config_map();
        let flag = config
            .get("readonly")
            .filter(|value| !value.is_null())
            .or_else(|| config.get("managed_by_env"));

        flag.is_some_and(crate::support::coerce::truthy)
    }

    /// The integration as the frontend receives it, without its config and webhook ID.
    pub fn to_array(&self) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert("id".to_owned(), self.id.clone().into());
        map.insert("workspace_id".to_owned(), self.workspace_id.clone().into());
        map.insert("user_id".to_owned(), self.user_id.clone().into());
        map.insert("category".to_owned(), self.category.value().into());
        map.insert("provider".to_owned(), self.provider.clone().into());
        map.insert("name".to_owned(), self.name.clone().into());
        map.insert("is_active".to_owned(), self.is_active.into());
        map.insert(
            "created_at".to_owned(),
            self.created_at.as_ref().map(json::format).into(),
        );
        map.insert(
            "updated_at".to_owned(),
            self.updated_at.as_ref().map(json::format).into(),
        );
        map.insert("scope".to_owned(), self.scope.clone().into());
        map.insert("team_id".to_owned(), self.team_id.clone().into());
        map.insert("stale".to_owned(), self.stale.into());
        map.insert("provider_status".to_owned(), self.provider_status().into());
        map.insert("provider_external_url".to_owned(), self.provider_external_url().into());
        map.insert("webhook_url".to_owned(), self.webhook_url().into());
        map.insert("is_readonly".to_owned(), self.is_readonly().into());

        map
    }
}
