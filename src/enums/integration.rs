use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::UnknownCase;
use crate::proprietary::enums::{IntegrationRepositoryProviderEnum, IntegrationVaultProviderEnum};

pub trait IntegrationProviderInterface {
    fn category(&self) -> IntegrationCategoryEnum;

    fn label(&self) -> &'static str;

    /// The connection status derived from the config, or `None` when the provider has no external setup flow.
    fn resolve_status(&self, config: &Value) -> Option<&'static str>;

    /// The external configuration URL, or `None` when the provider has no external management page.
    fn resolve_external_url(&self, config: &Value) -> Option<String>;
}

backed_enum! {
    pub enum IntegrationCategoryEnum {
        Ai = "ai",
        Repository = "repository",
        Vault = "vault",
        Messenger = "messenger",
        Other = "other",
    }
}

impl IntegrationCategoryEnum {
    pub fn resolve_provider(self, value: &str) -> Result<IntegrationProvider, UnknownCase> {
        Ok(match self {
            Self::Ai => IntegrationProvider::Ai(value.parse()?),
            Self::Repository => IntegrationProvider::Repository(value.parse()?),
            Self::Vault => IntegrationProvider::Vault(value.parse()?),
            Self::Messenger => IntegrationProvider::Messenger(value.parse()?),
            Self::Other => IntegrationProvider::Other(value.parse()?),
        })
    }

    pub fn provider_values(self) -> Vec<&'static str> {
        match self {
            Self::Ai => IntegrationAiProviderEnum::values(),
            Self::Repository => IntegrationRepositoryProviderEnum::values(),
            Self::Vault => IntegrationVaultProviderEnum::values(),
            Self::Messenger => IntegrationMessengerProviderEnum::values(),
            Self::Other => IntegrationOtherProviderEnum::values(),
        }
    }
}

backed_enum! {
    pub enum IntegrationAiProviderEnum {
        Openai = "openai",
        Gemini = "gemini",
        Anthropic = "anthropic",
        Mistral = "mistral",
    }
}

impl IntegrationProviderInterface for IntegrationAiProviderEnum {
    fn category(&self) -> IntegrationCategoryEnum {
        IntegrationCategoryEnum::Ai
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Openai => "OpenAI",
            Self::Gemini => "Gemini",
            Self::Anthropic => "Claude",
            Self::Mistral => "Mistral",
        }
    }

    fn resolve_status(&self, _config: &Value) -> Option<&'static str> {
        None
    }

    fn resolve_external_url(&self, _config: &Value) -> Option<String> {
        None
    }
}

backed_enum! {
    pub enum IntegrationMessengerProviderEnum {
        Telegram = "telegram",
        Discord = "discord",
        Slack = "slack",
    }
}

impl IntegrationProviderInterface for IntegrationMessengerProviderEnum {
    fn category(&self) -> IntegrationCategoryEnum {
        IntegrationCategoryEnum::Messenger
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Telegram => "Telegram",
            Self::Discord => "Discord",
            Self::Slack => "Slack",
        }
    }

    fn resolve_status(&self, _config: &Value) -> Option<&'static str> {
        None
    }

    fn resolve_external_url(&self, _config: &Value) -> Option<String> {
        None
    }
}

backed_enum! {
    pub enum IntegrationOtherProviderEnum {
        Mailbox = "mailbox",
    }
}

impl IntegrationProviderInterface for IntegrationOtherProviderEnum {
    fn category(&self) -> IntegrationCategoryEnum {
        IntegrationCategoryEnum::Other
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Mailbox => "Mailbox",
        }
    }

    fn resolve_status(&self, _config: &Value) -> Option<&'static str> {
        None
    }

    fn resolve_external_url(&self, _config: &Value) -> Option<String> {
        None
    }
}

/// An integration's `provider` column, whichever category it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntegrationProvider {
    Ai(IntegrationAiProviderEnum),
    Repository(IntegrationRepositoryProviderEnum),
    Vault(IntegrationVaultProviderEnum),
    Messenger(IntegrationMessengerProviderEnum),
    Other(IntegrationOtherProviderEnum),
}

impl IntegrationProvider {
    /// Resolves a stored provider without its category, trying each category in a fixed order.
    pub fn try_from_value(value: &str) -> Option<Self> {
        IntegrationAiProviderEnum::try_from_value(value)
            .map(Self::Ai)
            .or_else(|| IntegrationRepositoryProviderEnum::try_from_value(value).map(Self::Repository))
            .or_else(|| IntegrationVaultProviderEnum::try_from_value(value).map(Self::Vault))
            .or_else(|| IntegrationMessengerProviderEnum::try_from_value(value).map(Self::Messenger))
            .or_else(|| IntegrationOtherProviderEnum::try_from_value(value).map(Self::Other))
    }

    pub const fn value(self) -> &'static str {
        match self {
            Self::Ai(provider) => provider.value(),
            Self::Repository(provider) => provider.value(),
            Self::Vault(provider) => provider.value(),
            Self::Messenger(provider) => provider.value(),
            Self::Other(provider) => provider.value(),
        }
    }

    pub const fn ai(self) -> Option<IntegrationAiProviderEnum> {
        match self {
            Self::Ai(provider) => Some(provider),
            _ => None,
        }
    }

    pub const fn repository(self) -> Option<IntegrationRepositoryProviderEnum> {
        match self {
            Self::Repository(provider) => Some(provider),
            _ => None,
        }
    }

    pub const fn vault(self) -> Option<IntegrationVaultProviderEnum> {
        match self {
            Self::Vault(provider) => Some(provider),
            _ => None,
        }
    }

    pub const fn messenger(self) -> Option<IntegrationMessengerProviderEnum> {
        match self {
            Self::Messenger(provider) => Some(provider),
            _ => None,
        }
    }

    pub const fn other(self) -> Option<IntegrationOtherProviderEnum> {
        match self {
            Self::Other(provider) => Some(provider),
            _ => None,
        }
    }

    fn as_interface(&self) -> &dyn IntegrationProviderInterface {
        match self {
            Self::Ai(provider) => provider,
            Self::Repository(provider) => provider,
            Self::Vault(provider) => provider,
            Self::Messenger(provider) => provider,
            Self::Other(provider) => provider,
        }
    }
}

impl IntegrationProviderInterface for IntegrationProvider {
    fn category(&self) -> IntegrationCategoryEnum {
        self.as_interface().category()
    }

    fn label(&self) -> &'static str {
        self.as_interface().label()
    }

    fn resolve_status(&self, config: &Value) -> Option<&'static str> {
        self.as_interface().resolve_status(config)
    }

    fn resolve_external_url(&self, config: &Value) -> Option<String> {
        self.as_interface().resolve_external_url(config)
    }
}

impl std::fmt::Display for IntegrationProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.value())
    }
}

impl Serialize for IntegrationProvider {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.value())
    }
}

impl<'de> Deserialize<'de> for IntegrationProvider {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;

        Self::try_from_value(&value)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown integration provider \"{value}\"")))
    }
}
