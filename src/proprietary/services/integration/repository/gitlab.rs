// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::client::PendingRequest;
use serde_json::{Map, Value};

use super::{RemoteRepository, branch_names, entries, text};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::GitlabRepositoryConfig;
use crate::proprietary::services::integration::http;

pub async fn validate_credentials(config: &GitlabRepositoryConfig) -> IntegrationValidationResult {
    match try_validate(config).await {
        Ok(result) => result,
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

async fn try_validate(config: &GitlabRepositoryConfig) -> laravel::Result<IntegrationValidationResult> {
    if config.access_token().is_empty() {
        let version = secure_request(config).await?.get(api_url(config, "/version")).await?;
        if version.successful() {
            let body: Value = version.json().unwrap_or(Value::Null);
            let version = match &body["version"] {
                Value::String(version) => version.clone(),
                Value::Number(version) => version.to_string(),
                Value::Bool(version) => if *version { "1" } else { "" }.to_owned(),
                _ => "server".to_owned(),
            };

            return Ok(IntegrationValidationResult::success(
                None,
                Some(format!("GitLab {version}")),
            ));
        }

        let root = secure_request(config).await?.get(api_base_url(config)).await?;
        if root.successful() {
            return Ok(IntegrationValidationResult::success(
                None,
                Some("GitLab server".to_owned()),
            ));
        }

        return Ok(IntegrationValidationResult::failure(
            "Could not reach this GitLab server.",
        ));
    }

    let response = request(config).await?.get(api_url(config, "/user")).await?;
    if !response.successful() {
        return Ok(IntegrationValidationResult::failure(
            "Could not authenticate with GitLab.",
        ));
    }

    let body: Value = response.json().unwrap_or(Value::Null);
    let username = body["username"]
        .as_str()
        .or_else(|| body["name"].as_str())
        .unwrap_or("GitLab user");

    Ok(IntegrationValidationResult::success(None, Some(username.to_owned())))
}

pub async fn list_repositories(
    config: &GitlabRepositoryConfig,
    search: Option<&str>,
    per_page: i64,
) -> laravel::Result<Vec<RemoteRepository>> {
    let groups = group_names(config);
    let projects = fetch_projects(config, search, per_page).await?;

    Ok(projects
        .iter()
        .filter(|project| groups.is_empty() || matches_configured_group(project, &groups))
        .map(|project| RemoteRepository {
            id: text(project.get("id")),
            name: text(project.get("name")),
            full_name: text(project.get("path_with_namespace")),
            default_branch: project
                .get("default_branch")
                .filter(|value| !value.is_null())
                .map_or_else(|| "main".to_owned(), |value| text(Some(value))),
            url: text(project.get("web_url")),
            private: project.get("visibility").and_then(Value::as_str).unwrap_or("private") != "public",
        })
        .collect())
}

pub async fn list_branches(config: &GitlabRepositoryConfig, repo_full_name: &str) -> laravel::Result<Vec<String>> {
    let project = urlencoding::encode(repo_full_name);
    let response = request(config)
        .await?
        .get(api_url(config, &format!("/projects/{project}/repository/branches")))
        .query([("per_page", 100)])
        .await?;
    if !response.successful() {
        return Ok(Vec::new());
    }

    Ok(branch_names(&response.json().unwrap_or(Value::Null)))
}

pub async fn fetch_file(
    config: &GitlabRepositoryConfig,
    repo_full_name: &str,
    branch: &str,
    path: &str,
) -> laravel::Result<Option<String>> {
    let project = urlencoding::encode(repo_full_name);
    let file = urlencoding::encode(path);
    let response = request(config)
        .await?
        .get(api_url(
            config,
            &format!("/projects/{project}/repository/files/{file}/raw"),
        ))
        .query([("ref", branch)])
        .await?;

    Ok(response.successful().then(|| response.text().into_owned()))
}

async fn fetch_projects(
    config: &GitlabRepositoryConfig,
    search: Option<&str>,
    per_page: i64,
) -> laravel::Result<Vec<Map<String, Value>>> {
    let mut projects = Vec::new();
    let mut page = 1;

    loop {
        let mut query = vec![
            ("membership", "1".to_owned()),
            ("order_by", "last_activity_at".to_owned()),
            ("sort", "desc".to_owned()),
        ];
        if let Some(search) = search.filter(|search| !search.is_empty()) {
            query.push(("search", search.to_owned()));
        }
        query.push(("page", page.to_string()));
        query.push(("per_page", per_page.clamp(1, 100).to_string()));

        let response = request(config)
            .await?
            .get(api_url(config, "/projects"))
            .query(query)
            .await?;
        if !response.successful() {
            return Ok(Vec::new());
        }

        let body: Value = response.json().unwrap_or(Value::Null);
        let items: Vec<_> = entries(&body).into_iter().cloned().collect();
        let fetched_any = !items.is_empty();
        projects.extend(items);
        let total: usize = response
            .header("X-Total")
            .and_then(|total| total.trim().parse().ok())
            .unwrap_or(0);
        page += 1;

        if !(fetched_any && (total == 0 || projects.len() < total)) {
            return Ok(projects);
        }
    }
}

fn matches_configured_group(project: &Map<String, Value>, groups: &[String]) -> bool {
    let namespace_path = project
        .get("namespace")
        .and_then(|namespace| namespace.get("full_path"))
        .map(|path| text(Some(path)))
        .unwrap_or_default()
        .to_lowercase();
    let project_path = text(project.get("path_with_namespace")).to_lowercase();

    groups.iter().any(|group| {
        let group = group.trim().to_lowercase();
        if group.is_empty() {
            return false;
        }

        namespace_path == group
            || namespace_path.starts_with(&format!("{group}/"))
            || project_path == group
            || project_path.starts_with(&format!("{group}/"))
    })
}

async fn request(config: &GitlabRepositoryConfig) -> laravel::Result<PendingRequest> {
    let token = config.access_token();
    if token.is_empty() || token == "0" {
        return Err(laravel::Error::msg("GitLab account is not connected yet."));
    }

    Ok(secure_request(config).await?.token(token))
}

async fn secure_request(config: &GitlabRepositoryConfig) -> laravel::Result<PendingRequest> {
    http::for_url(&api_base_url(config)).await
}

fn api_url(config: &GitlabRepositoryConfig, path: &str) -> String {
    format!("{}/api/v4{path}", api_base_url(config).trim_end_matches('/'))
}

pub fn api_base_url(config: &GitlabRepositoryConfig) -> String {
    let base = config
        .internal_url()
        .filter(|url| !url.is_empty() && url != "0")
        .unwrap_or_else(|| config.base_url());

    base.trim_end_matches('/').to_owned()
}

fn group_names(config: &GitlabRepositoryConfig) -> Vec<String> {
    config
        .group_names()
        .split(',')
        .map(|group| group.trim().to_owned())
        .filter(|group| !group.is_empty() && group != "0")
        .collect()
}
