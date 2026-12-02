// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

//! Flows whose code lives in a repository file: resolving and syncing it, and the push webhooks
//! of each provider.

use hmac::{Hmac, KeyInit, Mac};
use laravel::auth::Authorizable;
use laravel::http::Request;
use serde::Serialize;
use serde_json::Value;
use sha2::Sha256;

use crate::enums::IntegrationCategoryEnum;
use crate::models::{Flow, Integration, User};
use crate::proprietary::enums::IntegrationRepositoryProviderEnum;
use crate::proprietary::models::FlowRepositoryLink;
use crate::proprietary::policies::{FlowPolicy, IntegrationPolicy};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::integration::repository;
use crate::support::coerce;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WebhookResult {
    pub authenticated: bool,
    pub valid_payload: bool,
    pub synced: u64,
}

impl WebhookResult {
    fn rejected() -> Self {
        Self::default()
    }

    fn invalid_payload() -> Self {
        Self {
            authenticated: true,
            ..Self::default()
        }
    }
}

/// The code of the flow's linked repository file, when `actor` may use the link's integration.
pub async fn resolve_code(flow: &Flow, actor: Option<&User>) -> laravel::Result<Option<String>> {
    let Some(actor) = actor else {
        return Ok(None);
    };
    let Some(link) = FlowRepositoryLink::query()
        .filter(FlowRepositoryLink::flow_id.eq(&flow.id))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let Some(integration) = link_integration(&link).await? else {
        return Ok(None);
    };
    if !integration.is_active
        || integration.stale
        || integration.workspace_id != flow.workspace_id
        || integration.category != IntegrationCategoryEnum::Repository
        || !actor.can(IntegrationPolicy::r#use, &integration).await?
    {
        return Ok(None);
    }
    let Ok(provider) = integration.repository_provider() else {
        return Ok(None);
    };

    match fetch_code(&link, &integration).await {
        Ok(code) => Ok(code),
        Err(_) => {
            tracing::warn!(
                flow_id = %flow.id,
                provider = %provider.value(),
                "FlowSource: failed to resolve repository code."
            );
            Ok(None)
        }
    }
}

/// Pulls the linked file into the flow's code. Whether the code was synced.
pub async fn sync_link(link: &FlowRepositoryLink) -> laravel::Result<bool> {
    let Some(integration) = link_integration(link).await? else {
        return Ok(false);
    };
    if !integration.is_active {
        return Ok(false);
    }
    let Ok(provider) = integration.repository_provider() else {
        return Ok(false);
    };

    match sync_with(link, &integration, provider).await {
        Ok(synced) => Ok(synced),
        Err(_) => {
            tracing::warn!(
                flow_id = %link.flow_id,
                provider = %provider.value(),
                "FlowSource: repository sync failed."
            );
            Ok(false)
        }
    }
}

/// Authenticates a push webhook of `provider` for the integration `webhook_id`, then syncs the
/// links of the pushed branches.
pub async fn process_webhook(
    provider: &str,
    webhook_id: &str,
    request: &Request,
    raw_body: &[u8],
) -> laravel::Result<WebhookResult> {
    let Ok(provider) = provider.parse::<IntegrationRepositoryProviderEnum>() else {
        return Ok(WebhookResult::rejected());
    };
    let Some(integration) = Integration::query()
        .filter(Integration::webhook_id.eq(webhook_id))
        .filter(Integration::category.eq(IntegrationCategoryEnum::Repository))
        .filter(Integration::provider.eq(provider.value()))
        .filter(Integration::is_active.eq(true))
        .filter(Integration::stale.eq(false))
        .first()
        .await?
    else {
        return Ok(WebhookResult::rejected());
    };
    if !verify_webhook(provider, &integration, raw_body, request) {
        return Ok(WebhookResult::rejected());
    }

    let payload = match serde_json::from_slice::<Value>(raw_body) {
        Ok(payload) if coerce::is_array(&payload) => payload,
        _ => return Ok(WebhookResult::invalid_payload()),
    };

    Ok(WebhookResult {
        authenticated: true,
        valid_payload: true,
        synced: process_push(provider, &payload, &integration, request).await?,
    })
}

async fn link_integration(link: &FlowRepositoryLink) -> laravel::Result<Option<Integration>> {
    let Some(integration_id) = &link.integration_id else {
        return Ok(None);
    };

    Integration::query()
        .filter(Integration::id.eq(integration_id))
        .first()
        .await
}

/// The vendor handlers' `resolveCode`: stale integrations and a disabled VCS resolve nothing.
async fn fetch_code(link: &FlowRepositoryLink, integration: &Integration) -> laravel::Result<Option<String>> {
    if integration.stale || !feature_flags::enabled("vcs_enabled").await? {
        return Ok(None);
    }

    repository::fetch_file(
        &integration.repository_config()?,
        &link.repo_full_name,
        &link.branch,
        &link.file_path,
    )
    .await
}

async fn sync_with(
    link: &FlowRepositoryLink,
    integration: &Integration,
    provider: IntegrationRepositoryProviderEnum,
) -> laravel::Result<bool> {
    let Some(mut flow) = Flow::query().filter(Flow::id.eq(&link.flow_id)).first().await? else {
        return Ok(false);
    };
    if flow.workspace_id != integration.workspace_id {
        return Ok(false);
    }
    let Some(code) = fetch_code(link, integration).await? else {
        return Ok(false);
    };

    flow.update().code(Some(code)).await?;
    let mut link = link.clone();
    link.update().last_synced_at(Some(laravel::now())).await?;
    tracing::info!(flow_id = %link.flow_id, "FlowSource[{}]: synced flow code", provider.value());

    Ok(true)
}

fn verify_webhook(
    provider: IntegrationRepositoryProviderEnum,
    integration: &Integration,
    raw_body: &[u8],
    request: &Request,
) -> bool {
    let config = integration.config_map();
    let config_string = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    };
    let header = |name: &str| request.header(name).filter(|value| !value.is_empty());

    match provider {
        IntegrationRepositoryProviderEnum::Github => {
            match (config_string("webhook_secret"), header("X-Hub-Signature-256")) {
                (Some(secret), Some(signature)) => {
                    hash_equals(&format!("sha256={}", hmac_hex(secret, raw_body)), signature)
                }
                _ => false,
            }
        }
        IntegrationRepositoryProviderEnum::Bitbucket => {
            match (config_string("webhook_secret"), header("X-Hub-Signature")) {
                (Some(secret), Some(signature)) => {
                    hash_equals(&format!("sha256={}", hmac_hex(secret, raw_body)), signature)
                }
                _ => false,
            }
        }
        IntegrationRepositoryProviderEnum::Gitlab => {
            let secret = match config.get("webhook_secret") {
                Some(Value::Null) | None => config.get("webhook_token"),
                secret => secret,
            };
            match (
                secret.and_then(Value::as_str).filter(|secret| !secret.is_empty()),
                header("X-Gitlab-Token"),
            ) {
                (Some(secret), Some(token)) => hash_equals(secret, token),
                _ => false,
            }
        }
        IntegrationRepositoryProviderEnum::Gitea => {
            if let Some(secret) = config_string("webhook_secret") {
                if let Some(signature) = header("X-Gitea-Signature") {
                    return hash_equals(&hmac_hex(secret, raw_body), signature);
                }

                return header("X-Hub-Signature-256").is_some_and(|signature| {
                    hash_equals(&format!("sha256={}", hmac_hex(secret, raw_body)), signature)
                });
            }

            let provided = header("X-Gitea-Token").or_else(|| header("Authorization"));
            match (config_string("webhook_token"), provided) {
                (Some(token), Some(provided)) => hash_equals(token, provided),
                _ => false,
            }
        }
    }
}

/// The vendor handlers' `processWebhook`: the number of links synced by the push.
async fn process_push(
    provider: IntegrationRepositoryProviderEnum,
    payload: &Value,
    integration: &Integration,
    request: &Request,
) -> laravel::Result<u64> {
    if !feature_flags::enabled("vcs_enabled").await? {
        return Ok(0);
    }

    let event = request.header(match provider {
        IntegrationRepositoryProviderEnum::Github => "X-GitHub-Event",
        IntegrationRepositoryProviderEnum::Gitlab => "X-Gitlab-Event",
        IntegrationRepositoryProviderEnum::Gitea => "X-Gitea-Event",
        IntegrationRepositoryProviderEnum::Bitbucket => "X-Event-Key",
    });
    let expected_event = match provider {
        IntegrationRepositoryProviderEnum::Gitlab => "Push Hook",
        IntegrationRepositoryProviderEnum::Bitbucket => "repo:push",
        _ => "push",
    };
    if event != Some(expected_event) {
        return Ok(0);
    }

    let repo_path = match provider {
        IntegrationRepositoryProviderEnum::Gitlab => ["project", "path_with_namespace"],
        _ => ["repository", "full_name"],
    };
    let Some(repo_full_name) = data_get(payload, &repo_path)
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
    else {
        return Ok(0);
    };

    let branches = match provider {
        IntegrationRepositoryProviderEnum::Bitbucket => bitbucket_branches(payload),
        _ => match pushed_branch(payload) {
            Some(branch) => vec![branch],
            None => return Ok(0),
        },
    };
    if branches.is_empty() {
        return Ok(0);
    }

    if provider == IntegrationRepositoryProviderEnum::Github {
        let installation_id = data_get(payload, &["installation", "id"])
            .and_then(coerce::scalar_string)
            .unwrap_or_default();
        if installation_id.is_empty() {
            return Ok(0);
        }
        let configured = integration
            .config_map()
            .get("installation_id")
            .and_then(coerce::scalar_string)
            .unwrap_or_default();
        if !hash_equals(&configured, &installation_id) {
            return Ok(0);
        }
    }

    sync_matching_links(provider, integration, repo_full_name, branches).await
}

fn pushed_branch(payload: &Value) -> Option<String> {
    let reference = payload.get("ref").and_then(Value::as_str)?;
    let branch = reference.strip_prefix("refs/heads/")?;

    (!branch.is_empty()).then(|| branch.to_owned())
}

fn bitbucket_branches(payload: &Value) -> Vec<String> {
    let mut branches: Vec<String> = Vec::new();
    let changes = data_get(payload, &["push", "changes"])
        .and_then(|changes| coerce::array_values(changes))
        .unwrap_or_default();
    for change in changes {
        let name = change
            .get("new")
            .and_then(|new| new.get("name"))
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty());
        if let Some(name) = name
            && !branches.iter().any(|branch| branch == name)
        {
            branches.push(name.to_owned());
        }
    }

    branches
}

async fn sync_matching_links(
    provider: IntegrationRepositoryProviderEnum,
    integration: &Integration,
    repo_full_name: &str,
    branches: Vec<String>,
) -> laravel::Result<u64> {
    let Some(owner) = User::query().filter(User::id.eq(&integration.user_id)).first().await? else {
        return Ok(0);
    };
    let links = FlowRepositoryLink::query()
        .filter(FlowRepositoryLink::integration_id.eq(&integration.id))
        .filter(FlowRepositoryLink::repo_full_name.eq(repo_full_name))
        .filter(FlowRepositoryLink::branch.is_in(branches))
        .get()
        .await?;

    let mut synced = 0;
    for link in links {
        let Some(flow) = Flow::query()
            .filter(Flow::id.eq(&link.flow_id))
            .filter(Flow::workspace_id.eq(&integration.workspace_id))
            .first()
            .await?
        else {
            continue;
        };
        if !owner.can(FlowPolicy::update, &flow).await? {
            continue;
        }

        match sync_with(&link, integration, provider).await {
            Ok(true) => synced += 1,
            Ok(false) => {}
            Err(_) => tracing::warn!(
                flow_id = %link.flow_id,
                "FlowSource[{}]: webhook sync failed.",
                provider.value()
            ),
        }
    }

    Ok(synced)
}

fn data_get<'a>(payload: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(payload, |value, key| value.get(*key))
}

fn hmac_hex(secret: &str, body: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any size");
    mac.update(body);

    hex::encode(mac.finalize().into_bytes())
}

fn hash_equals(known: &str, user: &str) -> bool {
    known.len() == user.len()
        && known
            .bytes()
            .zip(user.bytes())
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0
}
