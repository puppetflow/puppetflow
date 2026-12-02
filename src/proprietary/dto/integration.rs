// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use serde_json::{Map, Value};

use crate::dto::integration::{IntOrString, IntegrationConfigValues, PersistedIntegrationConfig, integration_config};
use crate::proprietary::enums::{IntegrationRepositoryProviderEnum, IntegrationVaultProviderEnum};

/// A repository integration's config, typed by its provider.
#[derive(Clone, Debug, PartialEq)]
pub enum RepositoryConfig {
    Github(GithubRepositoryConfig),
    Gitlab(GitlabRepositoryConfig),
    Bitbucket(BitbucketRepositoryConfig),
    Gitea(GiteaRepositoryConfig),
}

impl RepositoryConfig {
    pub fn hydrate(provider: IntegrationRepositoryProviderEnum, values: impl Into<IntegrationConfigValues>) -> Self {
        match provider {
            IntegrationRepositoryProviderEnum::Github => Self::Github(GithubRepositoryConfig::from_array(values)),
            IntegrationRepositoryProviderEnum::Gitlab => Self::Gitlab(GitlabRepositoryConfig::from_array(values)),
            IntegrationRepositoryProviderEnum::Gitea => Self::Gitea(GiteaRepositoryConfig::from_array(values)),
            IntegrationRepositoryProviderEnum::Bitbucket => {
                Self::Bitbucket(BitbucketRepositoryConfig::from_array(values))
            }
        }
    }
}

impl PersistedIntegrationConfig for RepositoryConfig {
    fn to_array(&self) -> &Map<String, Value> {
        match self {
            Self::Github(config) => config.to_array(),
            Self::Gitlab(config) => config.to_array(),
            Self::Bitbucket(config) => config.to_array(),
            Self::Gitea(config) => config.to_array(),
        }
    }
}

integration_config! {
    pub struct GithubRepositoryConfig;
}

impl GithubRepositoryConfig {
    pub fn app_id(&self) -> Option<IntOrString> {
        self.0.int_or_string("app_id")
    }

    pub fn slug(&self) -> String {
        self.0.string("slug", "")
    }

    pub fn pem(&self) -> String {
        self.0.string("pem", "")
    }

    pub fn installation_id(&self) -> Option<IntOrString> {
        self.0.int_or_string("installation_id")
    }

    pub fn webhook_secret(&self) -> String {
        self.0.string("webhook_secret", "")
    }

    pub fn with_installation_id(&self, installation_id: IntOrString) -> Self {
        Self(self.0.replacing("installation_id", installation_id))
    }
}

integration_config! {
    pub struct GitlabRepositoryConfig;
}

impl GitlabRepositoryConfig {
    pub fn base_url(&self) -> String {
        self.0.string("base_url", "https://gitlab.com")
    }

    pub fn internal_url(&self) -> Option<String> {
        self.0.nullable_string("internal_url")
    }

    pub fn application_id(&self) -> String {
        self.0.string("application_id", "")
    }

    pub fn application_secret(&self) -> String {
        self.0.string("application_secret", "")
    }

    pub fn redirect_uri(&self) -> Option<String> {
        self.0.nullable_string("redirect_uri")
    }

    pub fn access_token(&self) -> String {
        self.0.string("access_token", "")
    }

    pub fn group_names(&self) -> String {
        self.0.string("group_names", "")
    }

    pub fn authorize_url(&self) -> Option<String> {
        self.0.nullable_string("authorize_url")
    }

    pub fn with_authorize_url(&self, authorize_url: String) -> Self {
        Self(self.0.replacing("authorize_url", authorize_url))
    }

    pub fn with_oauth_tokens(&self, tokens: Map<String, Value>) -> Self {
        Self(self.0.merging(tokens))
    }
}

integration_config! {
    pub struct BitbucketRepositoryConfig;
}

impl BitbucketRepositoryConfig {
    pub fn email(&self) -> String {
        self.0.string("email", "")
    }

    pub fn username(&self) -> String {
        self.0.string("username", "")
    }

    pub fn api_token(&self) -> String {
        self.0.string("api_token", "")
    }

    pub fn workspace_name(&self) -> String {
        self.0.string("workspace_name", "")
    }
}

integration_config! {
    pub struct GiteaRepositoryConfig;
}

impl GiteaRepositoryConfig {
    pub fn base_url(&self) -> String {
        self.0.string("base_url", "https://gitea.com")
    }

    pub fn internal_url(&self) -> Option<String> {
        self.0.nullable_string("internal_url")
    }

    pub fn client_id(&self) -> String {
        self.0.string("client_id", "")
    }

    pub fn client_secret(&self) -> String {
        self.0.string("client_secret", "")
    }

    pub fn redirect_uri(&self) -> Option<String> {
        self.0.nullable_string("redirect_uri")
    }

    pub fn access_token(&self) -> String {
        self.0.string("access_token", "")
    }

    pub fn authorize_url(&self) -> Option<String> {
        self.0.nullable_string("authorize_url")
    }

    pub fn with_authorize_url(&self, authorize_url: String) -> Self {
        Self(self.0.replacing("authorize_url", authorize_url))
    }

    pub fn with_oauth_tokens(&self, tokens: Map<String, Value>) -> Self {
        Self(self.0.merging(tokens))
    }
}

/// A vault integration's config, typed by its provider.
#[derive(Clone, Debug, PartialEq)]
pub enum VaultConfig {
    OnePassword(OnePasswordVaultConfig),
    Hashicorp(HashicorpVaultConfig),
    AwsSecretsManager(AwsSecretsManagerConfig),
    AzureKeyVault(AzureKeyVaultConfig),
}

impl VaultConfig {
    pub fn hydrate(provider: IntegrationVaultProviderEnum, values: impl Into<IntegrationConfigValues>) -> Self {
        match provider {
            IntegrationVaultProviderEnum::Onepassword => Self::OnePassword(OnePasswordVaultConfig::from_array(values)),
            IntegrationVaultProviderEnum::HashicorpVault => Self::Hashicorp(HashicorpVaultConfig::from_array(values)),
            IntegrationVaultProviderEnum::AwsSecretsManager => {
                Self::AwsSecretsManager(AwsSecretsManagerConfig::from_array(values))
            }
            IntegrationVaultProviderEnum::AzureKeyVault => Self::AzureKeyVault(AzureKeyVaultConfig::from_array(values)),
        }
    }
}

impl PersistedIntegrationConfig for VaultConfig {
    fn to_array(&self) -> &Map<String, Value> {
        match self {
            Self::OnePassword(config) => config.to_array(),
            Self::Hashicorp(config) => config.to_array(),
            Self::AwsSecretsManager(config) => config.to_array(),
            Self::AzureKeyVault(config) => config.to_array(),
        }
    }
}

integration_config! {
    pub struct OnePasswordVaultConfig;
}

impl OnePasswordVaultConfig {
    pub fn server_url(&self) -> String {
        self.0.string("server_url", "")
    }

    pub fn token(&self) -> String {
        self.0.string("token", "")
    }
}

integration_config! {
    pub struct HashicorpVaultConfig;
}

impl HashicorpVaultConfig {
    pub fn server_url(&self) -> String {
        self.0.string("server_url", "")
    }

    pub fn token(&self) -> String {
        self.0.string("token", "")
    }

    pub fn namespace(&self) -> String {
        self.0.string("namespace", "")
    }

    pub fn mount(&self) -> String {
        self.0.string("mount", "")
    }
}

integration_config! {
    pub struct AwsSecretsManagerConfig;
}

impl AwsSecretsManagerConfig {
    pub fn region(&self) -> String {
        self.0.string("region", "")
    }

    pub fn access_key_id(&self) -> String {
        self.0.string("access_key_id", "")
    }

    pub fn secret_access_key(&self) -> String {
        self.0.string("secret_access_key", "")
    }

    pub fn session_token(&self) -> String {
        self.0.string("session_token", "")
    }
}

integration_config! {
    pub struct AzureKeyVaultConfig;
}

impl AzureKeyVaultConfig {
    pub fn vault_url(&self) -> String {
        self.0.string("vault_url", "")
    }

    pub fn tenant_id(&self) -> String {
        self.0.string("tenant_id", "")
    }

    pub fn client_id(&self) -> String {
        self.0.string("client_id", "")
    }

    pub fn client_secret(&self) -> String {
        self.0.string("client_secret", "")
    }
}
