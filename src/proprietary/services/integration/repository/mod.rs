// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

mod bitbucket;
mod gitea;
pub mod github;
pub mod github_app;
mod gitlab;

use serde::Serialize;
use serde_json::Value;

use crate::dto::integration::IntegrationValidationResult;
use crate::models::Integration;
use crate::proprietary::dto::integration::RepositoryConfig;
use crate::proprietary::enums::IntegrationRepositoryProviderEnum;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RemoteRepository {
    pub id: String,
    pub name: String,
    pub full_name: String,
    pub default_branch: String,
    pub url: String,
    pub private: bool,
}

pub async fn validate_credentials(config: &RepositoryConfig) -> IntegrationValidationResult {
    match config {
        RepositoryConfig::Github(config) => github::validate_credentials(config).await,
        RepositoryConfig::Gitlab(config) => gitlab::validate_credentials(config).await,
        RepositoryConfig::Gitea(config) => gitea::validate_credentials(config).await,
        RepositoryConfig::Bitbucket(config) => bitbucket::validate_credentials(config).await,
    }
}

pub async fn list_repositories(
    config: &RepositoryConfig,
    search: Option<&str>,
    _page: i64,
) -> laravel::Result<Vec<RemoteRepository>> {
    let raw_search = search.filter(|search| !search.is_empty());
    let search = raw_search.filter(|search| *search != "0");

    match config {
        RepositoryConfig::Github(config) => github::list_repositories(config, search).await,
        RepositoryConfig::Gitlab(config) => gitlab::list_repositories(config, raw_search, 30).await,
        RepositoryConfig::Gitea(config) => gitea::list_repositories(config, search, 30).await,
        RepositoryConfig::Bitbucket(config) => bitbucket::list_repositories(config, search).await,
    }
}

pub async fn list_branches(config: &RepositoryConfig, repo_full_name: &str) -> laravel::Result<Vec<String>> {
    match config {
        RepositoryConfig::Github(config) => github::list_branches(config, repo_full_name).await,
        RepositoryConfig::Gitlab(config) => gitlab::list_branches(config, repo_full_name).await,
        RepositoryConfig::Gitea(config) => gitea::list_branches(config, repo_full_name).await,
        RepositoryConfig::Bitbucket(config) => bitbucket::list_branches(config, repo_full_name).await,
    }
}

/// The raw contents of `path` on `branch`, or `None` when the provider can't serve it.
pub async fn fetch_file(
    config: &RepositoryConfig,
    repo_full_name: &str,
    branch: &str,
    path: &str,
) -> laravel::Result<Option<String>> {
    match config {
        RepositoryConfig::Github(config) => github::fetch_file(config, repo_full_name, branch, path).await,
        RepositoryConfig::Gitlab(config) => gitlab::fetch_file(config, repo_full_name, branch, path).await,
        RepositoryConfig::Gitea(config) => gitea::fetch_file(config, repo_full_name, branch, path).await,
        RepositoryConfig::Bitbucket(config) => bitbucket::fetch_file(config, repo_full_name, branch, path).await,
    }
}

impl Integration {
    pub fn repository_provider(&self) -> laravel::Result<IntegrationRepositoryProviderEnum> {
        self.provider
            .parse()
            .map_err(|error: crate::enums::UnknownCase| laravel::Error::msg(error.to_string()))
    }

    pub fn repository_config(&self) -> laravel::Result<RepositoryConfig> {
        Ok(RepositoryConfig::hydrate(
            self.repository_provider()?,
            self.config.as_deref().cloned(),
        ))
    }
}

fn entries(value: &Value) -> Vec<&serde_json::Map<String, Value>> {
    match value {
        Value::Array(items) => items.iter().filter_map(Value::as_object).collect(),
        Value::Object(items) => items.values().filter_map(Value::as_object).collect(),
        _ => Vec::new(),
    }
}

fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(true)) => "1".to_owned(),
        _ => String::new(),
    }
}

fn branch_names(value: &Value) -> Vec<String> {
    entries(value)
        .into_iter()
        .map(|branch| text(branch.get("name")))
        .collect()
}

fn matches_search(name: &str, full_name: &str, search: &str) -> bool {
    let search = search.to_lowercase();

    name.to_lowercase().contains(&search) || full_name.to_lowercase().contains(&search)
}

fn encode_path(path: &str) -> String {
    path.trim_start_matches('/')
        .split('/')
        .map(|segment| urlencoding::encode(segment).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}
