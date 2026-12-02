// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use laravel::cache;
use laravel::http::client;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::{RemoteRepository, branch_names, entries, matches_search, text};
use crate::dto::integration::IntegrationValidationResult;
use crate::proprietary::dto::integration::GithubRepositoryConfig;

const API: &str = "https://api.github.com";

pub async fn validate_credentials(config: &GithubRepositoryConfig) -> IntegrationValidationResult {
    let result: laravel::Result<bool> = async {
        let token = installation_token(config).await?;
        let response = client::get(format!("{API}/installation/repositories"))
            .token(token)
            .query([("per_page", 1)])
            .await?;

        Ok(response.successful())
    }
    .await;

    match result {
        Ok(true) => IntegrationValidationResult::success(
            None,
            Some(format!(
                "GitHub App #{}",
                config.app_id().map_or_else(|| "?".to_owned(), |id| id.to_string())
            )),
        ),
        Ok(false) => IntegrationValidationResult::failure("Could not authenticate with GitHub."),
        Err(error) => IntegrationValidationResult::failure(error.to_string()),
    }
}

pub async fn list_repositories(
    config: &GithubRepositoryConfig,
    search: Option<&str>,
) -> laravel::Result<Vec<RemoteRepository>> {
    let token = installation_token(config).await?;
    let mut items: Vec<serde_json::Map<String, Value>> = Vec::new();
    let mut page = 1;

    loop {
        let response = client::get(format!("{API}/installation/repositories"))
            .token(&token)
            .query([("per_page", 100), ("page", page)])
            .await?;
        let body: Value = response.json().unwrap_or(Value::Null);
        let repos: Vec<_> = entries(&body["repositories"]).into_iter().cloned().collect();
        let fetched_any = !repos.is_empty();
        items.extend(repos);
        let total_count = body["total_count"].as_i64().unwrap_or(0);
        page += 1;

        if !(i64::try_from(items.len()).unwrap_or(i64::MAX) < total_count && fetched_any) {
            break;
        }
    }

    items.sort_by(|a, b| text(b.get("pushed_at")).cmp(&text(a.get("pushed_at"))));

    Ok(items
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
            private: repo.get("private").and_then(Value::as_bool).unwrap_or(false),
        })
        .collect())
}

pub async fn list_branches(config: &GithubRepositoryConfig, repo_full_name: &str) -> laravel::Result<Vec<String>> {
    let token = installation_token(config).await?;
    let response = client::get(format!("{API}/repos/{repo_full_name}/branches"))
        .token(token)
        .query([("per_page", 100)])
        .await?;

    Ok(branch_names(&response.json().unwrap_or(Value::Null)))
}

pub async fn fetch_file(
    config: &GithubRepositoryConfig,
    repo_full_name: &str,
    branch: &str,
    path: &str,
) -> laravel::Result<Option<String>> {
    let token = installation_token(config).await?;
    let response = client::get(format!("{API}/repos/{repo_full_name}/contents/{path}"))
        .token(token)
        .header("Accept", "application/vnd.github.v3.raw")
        .query([("ref", branch)])
        .await?;

    Ok(response.successful().then(|| response.text().into_owned()))
}

/// The ID of the app's first installation, when the app has been installed somewhere.
pub async fn fetch_installation_id(config: &GithubRepositoryConfig) -> laravel::Result<Option<String>> {
    let jwt = app_jwt(
        &config.app_id().map(|id| id.to_string()).unwrap_or_default(),
        &config.pem(),
    )?;
    let response = client::get(format!("{API}/app/installations"))
        .header("Authorization", format!("Bearer {jwt}"))
        .header("Accept", "application/vnd.github+json")
        .await?;
    let installations: Value = response.json().unwrap_or(Value::Null);
    if !response.successful() {
        return Ok(None);
    }

    Ok(entries(&installations)
        .first()
        .map(|installation| text(installation.get("id"))))
}

async fn installation_token(config: &GithubRepositoryConfig) -> laravel::Result<String> {
    let Some(installation_id) = config
        .installation_id()
        .map(|id| id.to_string())
        .filter(|id| !id.is_empty() && id != "0")
    else {
        return Err(laravel::Error::msg(
            "GitHub App installation ID is missing. The app may not be installed yet.",
        ));
    };

    let config = config.clone();
    let key = format!("github_inst_token_{installation_id}");

    cache::remember(&key, 3000.seconds(), async move || {
        let jwt = app_jwt(
            &config.app_id().map(|id| id.to_string()).unwrap_or_default(),
            &config.pem(),
        )?;
        let response = client::post(format!("{API}/app/installations/{installation_id}/access_tokens"))
            .header("Authorization", format!("Bearer {jwt}"))
            .header("Accept", "application/vnd.github+json")
            .await?;
        if !response.successful() {
            return Err(laravel::Error::msg(format!(
                "Failed to get installation token: {}",
                response.text()
            )));
        }

        let body: Value = response.json().unwrap_or(Value::Null);
        match body["token"].as_str() {
            Some(token) if !token.is_empty() => Ok(token.to_owned()),
            _ => Err(laravel::Error::msg("GitHub returned an invalid installation token.")),
        }
    })
    .await
}

/// An RS256 JWT that authenticates as the GitHub App for ten minutes.
pub fn app_jwt(app_id: &str, pem: &str) -> laravel::Result<String> {
    let now = laravel::now().timestamp().as_second();
    let header = URL_SAFE_NO_PAD.encode(json!({ "typ": "JWT", "alg": "RS256" }).to_string());
    let claims = URL_SAFE_NO_PAD.encode(json!({ "iat": now - 60, "exp": now + 600, "iss": app_id }).to_string());
    let message = format!("{header}.{claims}");

    let key = private_key(pem)?;
    let mut signature = vec![0; key.public_modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        message.as_bytes(),
        &mut signature,
    )
    .map_err(|_| laravel::Error::msg("Unable to sign the GitHub App token."))?;

    Ok(format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature)))
}

fn private_key(pem: &str) -> laravel::Result<RsaKeyPair> {
    let body: String = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .flat_map(str::split_whitespace)
        .collect();
    let der = STANDARD
        .decode(body)
        .map_err(|_| laravel::Error::msg("OpenSSL unable to validate key"))?;

    RsaKeyPair::from_pkcs8(&der)
        .or_else(|_| RsaKeyPair::from_der(&der))
        .map_err(|_| laravel::Error::msg("OpenSSL unable to validate key"))
}
