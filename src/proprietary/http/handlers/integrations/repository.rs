// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::prelude::*;
use laravel::validation::{Rule, Rules, ValidatesRequest, invalid};
use serde_json::{Map, Value};

use crate::enums::IntegrationCategoryEnum;
use crate::http::CurrentContext;
use crate::http::handlers::integrations::messenger::{
    Ability, authorize_integration, ensure_category, find_workspace_integration,
};
use crate::models::Integration;
use crate::proprietary::dto::integration::{GithubRepositoryConfig, RepositoryConfig};
use crate::proprietary::enums::IntegrationRepositoryProviderEnum;
use crate::proprietary::policies::IntegrationPolicy;
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::repository;
use crate::support::crypt::SafeEncrypted;

#[laravel::input]
pub struct ValidateRepository {
    integration_id: Option<String>,
    #[validate(required_without(integration_id))]
    provider: Option<String>,
    #[validate(required_without(integration_id))]
    config: Option<Map<String, Value>>,
}

impl ValidatesRequest for ValidateRepository {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("provider", [Rule::one_of(IntegrationRepositoryProviderEnum::values())]))
    }
}

#[laravel::query]
pub struct RepositoryFilters {
    search: Option<String>,
    page: Option<i64>,
}

#[laravel::query]
pub struct BranchFilters {
    repo: Option<String>,
}

pub async fn validate(
    CurrentContext { user, workspace, .. }: CurrentContext,
    request: Request,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_disabled("vcs_enabled").await?;
    let input: ValidateRepository = request.validate().await?;

    let config = match input.integration_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => {
            let Some(integration) = find_workspace_integration(&workspace.id, id).await? else {
                invalid!(integration_id => "The selected integration id is invalid.");
            };
            feature_flags::abort_if_integration_unavailable(&integration).await?;
            user.authorize(IntegrationPolicy::r#use, &integration).await?;
            ensure_category(&integration, IntegrationCategoryEnum::Repository)?;

            let values = match input.config.filter(|config| !config.is_empty()) {
                Some(config) => integration.merge_config_preserving_blank(config),
                None => integration.config_map(),
            };
            RepositoryConfig::hydrate(integration.repository_provider()?, Value::Object(values))
        }
        None => {
            let provider = input
                .provider
                .as_deref()
                .and_then(IntegrationRepositoryProviderEnum::try_from_value)
                .ok_or_else(|| laravel::abort_with(422, "A repository provider is required."))?;
            let config = input
                .config
                .ok_or_else(|| laravel::abort_with(422, "Repository configuration is required."))?;

            RepositoryConfig::hydrate(provider, Value::Object(config))
        }
    };

    Ok(Json(serde_json::to_value(
        repository::validate_credentials(&config).await,
    )?))
}

pub async fn list_remote_repositories(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut integration: Integration,
    Query(filters): Query<RepositoryFilters>,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_integration_unavailable(&integration).await?;
    authorize_integration(&user, &workspace, &integration, Ability::Use).await?;
    ensure_category(&integration, IntegrationCategoryEnum::Repository)?;
    auto_resolve_github_installation(&mut integration).await?;

    let repositories = repository::list_repositories(
        &integration.repository_config()?,
        filters.search.as_deref(),
        filters.page.unwrap_or(1),
    )
    .await?;

    Ok(Json(serde_json::to_value(repositories)?))
}

pub async fn list_branches(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut integration: Integration,
    Query(filters): Query<BranchFilters>,
) -> laravel::Result<Json<Value>> {
    feature_flags::abort_if_integration_unavailable(&integration).await?;
    authorize_integration(&user, &workspace, &integration, Ability::Use).await?;
    ensure_category(&integration, IntegrationCategoryEnum::Repository)?;
    auto_resolve_github_installation(&mut integration).await?;

    let Some(repo) = filters.repo.filter(|repo| !repo.is_empty()) else {
        return Err(laravel::abort_with(422, "repo query parameter is required."));
    };
    let branches = repository::list_branches(&integration.repository_config()?, &repo).await?;

    Ok(Json(serde_json::to_value(branches)?))
}

/// Stores the installation of a GitHub App that was installed without coming back through setup.
async fn auto_resolve_github_installation(integration: &mut Integration) -> laravel::Result<()> {
    if integration.provider != IntegrationRepositoryProviderEnum::Github.value() {
        return Ok(());
    }

    let config = GithubRepositoryConfig::from_array(integration.config.as_deref().cloned());
    if config.installation_id().is_some() {
        return Ok(());
    }

    if let Some(installation_id) = repository::github::fetch_installation_id(&config)
        .await?
        .filter(|id| !id.is_empty() && id != "0")
    {
        let config = config.with_installation_id(crate::dto::integration::IntOrString::String(installation_id));
        integration
            .update()
            .config(SafeEncrypted::new(config.into_value())?)
            .await?;
    }

    Ok(())
}
