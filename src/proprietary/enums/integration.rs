// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use serde_json::Value;

use crate::enums::{IntegrationCategoryEnum, IntegrationProviderInterface, backed_enum};
use crate::proprietary::dto::integration::{
    BitbucketRepositoryConfig, GiteaRepositoryConfig, GithubRepositoryConfig, GitlabRepositoryConfig,
};

backed_enum! {
    pub enum IntegrationRepositoryProviderEnum {
        Github = "github",
        Gitlab = "gitlab",
        Bitbucket = "bitbucket",
        Gitea = "gitea",
    }
}

impl IntegrationRepositoryProviderEnum {
    /// Stores the OAuth authorize URL in the config of providers that need one. `authorize_url`
    /// builds the provider's `integrations.{gitlab,gitea}.authorize` route URL for the integration.
    pub fn initialize_config(
        self,
        config: Value,
        authorize_url: impl FnOnce(Self) -> laravel::Result<String>,
    ) -> laravel::Result<Value> {
        Ok(match self {
            Self::Gitlab => GitlabRepositoryConfig::from_array(config)
                .with_authorize_url(authorize_url(self)?)
                .into_value(),
            Self::Gitea => GiteaRepositoryConfig::from_array(config)
                .with_authorize_url(authorize_url(self)?)
                .into_value(),
            Self::Github | Self::Bitbucket => config,
        })
    }
}

impl IntegrationProviderInterface for IntegrationRepositoryProviderEnum {
    fn category(&self) -> IntegrationCategoryEnum {
        IntegrationCategoryEnum::Repository
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Github => "GitHub",
            Self::Gitlab => "GitLab",
            Self::Bitbucket => "Bitbucket",
            Self::Gitea => "Gitea",
        }
    }

    fn resolve_status(&self, config: &Value) -> Option<&'static str> {
        let pending = match self {
            Self::Github => GithubRepositoryConfig::from_array(config).app_id().is_none(),
            Self::Gitlab => GitlabRepositoryConfig::from_array(config).access_token().is_empty(),
            Self::Bitbucket => BitbucketRepositoryConfig::from_array(config).api_token().is_empty(),
            Self::Gitea => GiteaRepositoryConfig::from_array(config).access_token().is_empty(),
        };

        Some(if pending { "pending" } else { "connected" })
    }

    fn resolve_external_url(&self, config: &Value) -> Option<String> {
        match self {
            Self::Github => {
                let slug = GithubRepositoryConfig::from_array(config).slug();

                (!slug.is_empty()).then(|| format!("https://github.com/apps/{slug}/installations/new"))
            }
            Self::Gitlab => GitlabRepositoryConfig::from_array(config).authorize_url(),
            Self::Gitea => GiteaRepositoryConfig::from_array(config).authorize_url(),
            Self::Bitbucket => None,
        }
    }
}

backed_enum! {
    pub enum IntegrationVaultProviderEnum {
        Onepassword = "onepassword",
        HashicorpVault = "hashicorp_vault",
        AwsSecretsManager = "aws_secrets_manager",
        AzureKeyVault = "azure_key_vault",
    }
}

impl IntegrationProviderInterface for IntegrationVaultProviderEnum {
    fn category(&self) -> IntegrationCategoryEnum {
        IntegrationCategoryEnum::Vault
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Onepassword => "1Password",
            Self::HashicorpVault => "HashiCorp Vault",
            Self::AwsSecretsManager => "AWS Secrets Manager",
            Self::AzureKeyVault => "Azure Key Vault",
        }
    }

    fn resolve_status(&self, _config: &Value) -> Option<&'static str> {
        None
    }

    fn resolve_external_url(&self, _config: &Value) -> Option<String> {
        None
    }
}
