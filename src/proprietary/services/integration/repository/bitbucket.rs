// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client::{self, PendingRequest};
use serde_json::{Map, Value};

use super::{RemoteRepository, encode_path, entries, matches_search, text};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::BitbucketRepositoryConfig;

const API_BASE: &str = "https://api.bitbucket.org/2.0";

pub async fn validate_credentials(config: &BitbucketRepositoryConfig) -> IntegrationValidationResult {
    let result: laravel::Result<bool> = async {
        let response = request(config)?
            .get(repositories_url(config))
            .query([("role", "member"), ("pagelen", "1")])
            .await?;

        Ok(response.successful())
    }
    .await;

    match result {
        Ok(true) => {
            let username = [config.username(), config.email()]
                .into_iter()
                .find(|value| !value.is_empty() && value != "0")
                .unwrap_or_else(|| "Bitbucket user".to_owned());

            IntegrationValidationResult::success(None, Some(username))
        }
        Ok(false) => IntegrationValidationResult::failure(
            "Could not access Bitbucket repositories with this token. Check the email, token scopes, and workspace slug.",
        ),
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

pub async fn list_repositories(
    config: &BitbucketRepositoryConfig,
    search: Option<&str>,
) -> laravel::Result<Vec<RemoteRepository>> {
    let repositories = fetch_paginated(
        config,
        repositories_url(config),
        vec![("role", "member".to_owned()), ("sort", "-updated_on".to_owned())],
    )
    .await?;

    Ok(repositories
        .iter()
        .filter(|repo| {
            search.is_none_or(|search| matches_search(&text(repo.get("name")), &text(repo.get("full_name")), search))
        })
        .map(|repo| {
            let full_name = text(repo.get("full_name"));

            RemoteRepository {
                id: repo
                    .get("uuid")
                    .filter(|value| !value.is_null())
                    .map_or_else(|| full_name.clone(), |value| text(Some(value))),
                name: text(repo.get("name")),
                default_branch: repo
                    .get("mainbranch")
                    .and_then(|branch| branch.get("name"))
                    .filter(|value| !value.is_null())
                    .map_or_else(|| "main".to_owned(), |value| text(Some(value))),
                url: repo
                    .get("links")
                    .and_then(|links| links.get("html"))
                    .and_then(|html| html.get("href"))
                    .filter(|value| !value.is_null())
                    .map_or_else(
                        || format!("https://bitbucket.org/{full_name}"),
                        |value| text(Some(value)),
                    ),
                private: repo.get("is_private").and_then(Value::as_bool).unwrap_or(true),
                full_name,
            }
        })
        .collect())
}

pub async fn list_branches(config: &BitbucketRepositoryConfig, repo_full_name: &str) -> laravel::Result<Vec<String>> {
    let branches = fetch_paginated(
        config,
        format!("{API_BASE}/repositories/{repo_full_name}/refs/branches"),
        Vec::new(),
    )
    .await?;

    Ok(branches.iter().map(|branch| text(branch.get("name"))).collect())
}

pub async fn fetch_file(
    config: &BitbucketRepositoryConfig,
    repo_full_name: &str,
    branch: &str,
    path: &str,
) -> laravel::Result<Option<String>> {
    let response = request(config)?
        .get(format!(
            "{API_BASE}/repositories/{repo_full_name}/src/{}/{}",
            urlencoding::encode(branch),
            encode_path(path)
        ))
        .await?;

    Ok(response.successful().then(|| response.text().into_owned()))
}

fn request(config: &BitbucketRepositoryConfig) -> laravel::Result<PendingRequest> {
    let email = config.email();
    let username = if email.is_empty() || email == "0" {
        config.username()
    } else {
        email
    };
    let token = config.api_token();

    if username.is_empty() || username == "0" || token.is_empty() || token == "0" {
        return Err(laravel::Error::msg(
            "Bitbucket email or username and API token are required.",
        ));
    }

    Ok(client::base_url(API_BASE).basic_auth(username, token))
}

async fn fetch_paginated(
    config: &BitbucketRepositoryConfig,
    url: String,
    query: Vec<(&str, String)>,
) -> laravel::Result<Vec<Map<String, Value>>> {
    let mut items = Vec::new();
    let mut next_url = Some(url);
    let mut next_query = vec![("pagelen", "100".to_owned())];
    next_query.extend(query);

    while let Some(url) = next_url.take() {
        let mut pending = request(config)?.get(url);
        if !next_query.is_empty() {
            pending = pending.query(std::mem::take(&mut next_query));
        }

        let response = pending.await?;
        if !response.successful() {
            return Ok(Vec::new());
        }

        let body: Value = response.json().unwrap_or(Value::Null);
        items.extend(entries(&body["values"]).into_iter().cloned());
        next_url = body["next"].as_str().filter(|next| !next.is_empty()).map(str::to_owned);
    }

    Ok(items)
}

fn repositories_url(config: &BitbucketRepositoryConfig) -> String {
    let workspace = config.workspace_name().trim().to_owned();
    if workspace.is_empty() {
        return format!("{API_BASE}/repositories");
    }

    format!("{API_BASE}/repositories/{}", urlencoding::encode(&workspace))
}
