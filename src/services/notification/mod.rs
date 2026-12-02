pub mod drivers;

use laravel::auth::Authorizable;
use serde::Serialize;
use serde_json::Value;

use crate::enums::IntegrationCategoryEnum;
use crate::models::{Integration, NotificationChannel, User};
use crate::proprietary::policies::IntegrationPolicy;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SendResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SendResult {
    pub fn sent() -> Self {
        Self { ok: true, error: None }
    }

    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(error.into()),
        }
    }
}

/// Sends `message` to the channel's chat with the credentials `actor` may use.
pub async fn send_message(channel: &NotificationChannel, actor: &User, message: &str) -> laravel::Result<SendResult> {
    let token = channel.runtime_token(actor, &channel.workspace_id).await?;
    let chat_id = channel.chat_id()?;
    let (Some(token), Some(chat_id)) = (token, chat_id) else {
        return Err(laravel::Error::msg("Notification channel credentials are incomplete."));
    };

    Ok(drivers::send(&channel.provider, &token, &chat_id, message).await)
}

impl NotificationChannel {
    pub async fn token(&self) -> laravel::Result<Option<String>> {
        if let Some(integration) = self.linked_messenger_integration().await? {
            return credential(integration.config_value("token"));
        }

        credential(self.config_value("token"))
    }

    /// The bot token a run started by `actor` in `workspace_id` may use. A linked messenger
    /// integration must still be usable by the actor.
    pub async fn runtime_token(&self, actor: &User, workspace_id: &str) -> laravel::Result<Option<String>> {
        let Some(integration_id) = self.messenger_integration_id.as_deref().filter(|id| !id.is_empty()) else {
            return self.token().await;
        };

        let integration = Integration::find(integration_id).await?;
        let usable = match &integration {
            Some(integration) => {
                integration.workspace_id == workspace_id
                    && integration.category == IntegrationCategoryEnum::Messenger
                    && integration.is_active
                    && !integration.stale
                    && actor.can(IntegrationPolicy::r#use, integration).await?
            }
            None => false,
        };
        let Some(integration) = integration.filter(|_| usable) else {
            return Err(laravel::abort_with(
                403,
                "The linked messenger integration is no longer available.",
            ));
        };

        credential(integration.config_value("token"))
    }

    pub fn chat_id(&self) -> laravel::Result<Option<String>> {
        credential(self.config_value("chat_id"))
    }

    pub async fn app_token(&self) -> laravel::Result<Option<String>> {
        if let Some(integration) = self.linked_messenger_integration().await? {
            return credential(integration.config_value("app_token"));
        }

        credential(self.config_value("app_token"))
    }

    pub fn config_value(&self, key: &str) -> Option<Value> {
        match self.config.as_ref() {
            Some(Value::Object(config)) => config.get(key).cloned(),
            _ => None,
        }
    }

    async fn linked_messenger_integration(&self) -> laravel::Result<Option<Integration>> {
        match self.messenger_integration_id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => Integration::find(id).await,
            None => Ok(None),
        }
    }
}

impl Integration {
    pub fn config_value(&self, key: &str) -> Option<Value> {
        match self.config.as_deref() {
            Some(Value::Object(config)) => config.get(key).cloned(),
            _ => None,
        }
    }
}

fn credential(value: Option<Value>) -> laravel::Result<Option<String>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(laravel::Error::msg(
            "Notification channel credential must be a string or null.",
        )),
    }
}
