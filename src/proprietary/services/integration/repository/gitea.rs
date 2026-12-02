// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client::PendingRequest;
use serde_json::{Map, Value};

use super::{RemoteRepository, branch_names, encode_path, entries, matches_search, text};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::GiteaRepositoryConfig;
use crate::proprietary::services::integration::http;

pub async fn validate_credentials(config: &GiteaRepositoryConfig) -> IntegrationValidationResult {
    match try_validate(config).await {
        Ok(result) => result,
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

async fn try_validate(config: &GiteaRepositoryConfig) -> laravel::Result<IntegrationValidationResult> {
    if config.access_token().is_empty() {
        let response = secure_request(config).await?.get(api_url(config, "/version")).await?;
        if !response.successful() {
            return Ok(IntegrationValidationResult::failure(
                "Could not reach this Gitea server.",
            ));
        }

        let body: Value = response.json().unwrap_or(Value::Null);
        let version = match &body["version"] {
            Value::String(version) => version.clone(),
            Value::Number(version) => version.to_string(),
            Value::Bool(version) => if *version { "1" } else { "" }.to_owned(),
            _ => "server".to_owned(),
        };

        return Ok(IntegrationValidationResult::success(
            None,
            Some(format!("Gitea {version}")),
        ));
    }

    let response = request(config).await?.get(api_url(config, "/user")).await?;
    if !response.successful() {
        return Ok(IntegrationValidationResult::failure(
            "Could not authenticate with Gitea.",
        ));
    }

    let body: Value = response.json().unwrap_or(Value::Null);
    let username = body["login"]
        .as_str()
        .or_else(|| body["username"].as_str())
        .unwrap_or("Gitea user");

    Ok(IntegrationValidationResult::success(None, Some(username.to_owned())))
}

pub async fn list_repositories(
    config: &GiteaRepositoryConfig,
    search: Option<&str>,
    per_page: i64,
) -> laravel::Result<Vec<RemoteRepository>> {
    let repositories = fetch_paginated(config, "/user/repos", per_page.clamp(1, 50)).await?;

    Ok(repositories
        .iter()
        .filter(|repo| {
            search.is_none_or(|search| matches_search(&text(repo.get("name")), &text(repo.get("full_name")), search))
        })
        .map(|repo| RemoteRepository {
            id: text(repo.get("id")),
            name: text(repo.get("name")),
            full_name: text(repo.get("full_name")),
            default_branch: repo
                .get("default_branch")
                .filter(|value| !value.is_null())
                .map_or_else(|| "main".to_owned(), |value| text(Some(value))),
            url: text(repo.get("html_url")),
            private: repo.get("private").and_then(Value::as_bool).unwrap_or(true),
        })
        .collect())
}

pub async fn list_branches(config: &GiteaRepositoryConfig, repo_full_name: &str) -> laravel::Result<Vec<String>> {
    let response = request(config)
        .await?
        .get(api_url(config, &format!("/repos/{repo_full_name}/branches")))
        .query([("limit", 100)])
        .await?;
    if !response.successful() {
        return Ok(Vec::new());
    }

    Ok(branch_names(&response.json().unwrap_or(Value::Null)))
}

pub async fn fetch_file(
    config: &GiteaRepositoryConfig,
    repo_full_name: &str,
    branch: &str,
    path: &str,
) -> laravel::Result<Option<String>> {
    let response = request(config)
        .await?
        .get(api_url(
            config,
            &format!("/repos/{repo_full_name}/raw/{}", encode_path(path)),
        ))
        .query([("ref", branch)])
        .await?;

    Ok(response.successful().then(|| response.text().into_owned()))
}

async fn fetch_paginated(
    config: &GiteaRepositoryConfig,
    path: &str,
    limit: i64,
) -> laravel::Result<Vec<Map<String, Value>>> {
    let mut items = Vec::new();
    let mut page = 1;

    loop {
        let response = request(config)
            .await?
            .get(api_url(config, path))
            .query([("page", page), ("limit", limit)])
            .await?;
        if !response.successful() {
            return Ok(Vec::new());
        }

        let body: Value = response.json().unwrap_or(Value::Null);
        let page_items: Vec<_> = entries(&body).into_iter().cloned().collect();
        let count = page_items.len();
        items.extend(page_items);
        page += 1;

        if i64::try_from(count).unwrap_or_default() != limit {
            return Ok(items);
        }
    }
}

async fn request(config: &GiteaRepositoryConfig) -> laravel::Result<PendingRequest> {
    let token = config.access_token();
    if token.is_empty() || token == "0" {
        return Err(laravel::Error::msg("Gitea account is not connected yet."));
    }

    Ok(secure_request(config).await?.token(token))
}

async fn secure_request(config: &GiteaRepositoryConfig) -> laravel::Result<PendingRequest> {
    http::for_url(&api_base_url(config)).await
}

fn api_url(config: &GiteaRepositoryConfig, path: &str) -> String {
    format!("{}/api/v1{path}", api_base_url(config).trim_end_matches('/'))
}

pub fn api_base_url(config: &GiteaRepositoryConfig) -> String {
    let base = config
        .internal_url()
        .filter(|url| !url.is_empty() && url != "0")
        .unwrap_or_else(|| config.base_url());

    base.trim_end_matches('/').to_owned()
}
