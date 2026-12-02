use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::db::{self, col};
use laravel::http::client::reqwest::Url;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::puppetflow::Puppetflow;
use crate::models::{McpAccessToken, McpBrokerAuthorizationCode, User, Workspace};
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::services::feature_flags;

const AUTHORIZATION_CODE_TTL_SECONDS: i64 = 120;

/// A workspace picker option shared by the broker and instance-level OAuth authorization screens.
#[derive(Debug, Clone, Serialize)]
pub struct EligibleWorkspace {
    pub id: String,
    pub name: String,
    pub slug: String,
}

pub async fn eligible_workspaces(user: &User) -> laravel::Result<Vec<EligibleWorkspace>> {
    Ok(eligible_workspace_query(user)
        .order_by(Workspace::name)
        .get()
        .await?
        .into_iter()
        .map(|workspace| EligibleWorkspace {
            id: workspace.id,
            name: workspace.name,
            slug: workspace.slug,
        })
        .collect())
}

pub async fn eligible_workspace(user: &User, workspace_id: &str) -> laravel::Result<Option<Workspace>> {
    eligible_workspace_query(user)
        .filter(Workspace::id.eq(workspace_id))
        .first()
        .await
}

pub async fn create_authorization_code(
    user: &User,
    workspace_id: &str,
    redirect_uri: &str,
    code_challenge: &str,
) -> laravel::Result<String> {
    ensure_available().await?;

    let workspace = eligible_workspace(user, workspace_id).await?.or_abort(404)?;
    let plain_code = format!("mcp_ac_{}", laravel::str::random(64));

    McpBrokerAuthorizationCode::query()
        .filter(McpBrokerAuthorizationCode::expires_at.le(laravel::now().timestamp()))
        .delete()
        .await?;
    create!(McpBrokerAuthorizationCode {
        code_hash: sha256(&plain_code),
        user_id: &user.id,
        workspace_id: &workspace.id,
        redirect_uri: redirect_uri,
        code_challenge: code_challenge,
        expires_at: laravel::now().plus(AUTHORIZATION_CODE_TTL_SECONDS.seconds()),
    })
    .await?;

    Ok(plain_code)
}

/// Exchanges a broker authorization code for a workspace MCP access token, or `None` when the
/// code is unknown, expired, issued for another callback or fails the PKCE check.
pub async fn exchange(plain_code: &str, code_verifier: &str) -> laravel::Result<Option<Value>> {
    ensure_available().await?;
    McpBrokerAuthorizationCode::query()
        .filter(McpBrokerAuthorizationCode::expires_at.le(laravel::now().timestamp()))
        .delete()
        .await?;
    let callback_url = configured_callback_url().unwrap_or_default();

    db::transaction_with_attempts(3, async |_| {
        let authorization = McpBrokerAuthorizationCode::query()
            .filter(McpBrokerAuthorizationCode::code_hash.eq(sha256(plain_code)))
            .lock_for_update()
            .first()
            .await?;
        let Some(authorization) = authorization else {
            return Ok(None);
        };
        if authorization.expires_at.is_past()
            || authorization.redirect_uri != callback_url
            || authorization.code_challenge != s256_challenge(code_verifier)
        {
            return Ok(None);
        }

        let Some(user) = User::find(authorization.user_id.clone()).await? else {
            return Ok(None);
        };
        let Some(workspace) = eligible_workspace(&user, &authorization.workspace_id).await? else {
            return Ok(None);
        };

        McpBrokerAuthorizationCode::query()
            .filter(McpBrokerAuthorizationCode::id.eq(authorization.id))
            .delete()
            .await?;

        let plain_token = format!("mcp_{}", laravel::str::random(56));
        create!(McpAccessToken {
            workspace_id: &workspace.id,
            user_id: &user.id,
            name: "Central MCP Broker",
            token_hash: sha256(&plain_token),
            token_preview: token_preview(&plain_token),
            broker_created: true,
        })
        .await?;

        Ok(Some(json!({
            "access_token": plain_token,
            "token_type": "Bearer",
            "workspace": {
                "id": workspace.id,
                "name": workspace.name,
                "slug": workspace.slug,
                "lookup_key": workspace.lookup_key,
            },
            "user": {
                "id": user.id,
                "name": user.name,
                "email": user.email,
                "email_verified": user.email_verified_at.is_some(),
            },
            "instance_origin": instance_origin(),
        })))
    })
    .await
}

pub async fn revoke_access_token(plain_token: &str) -> laravel::Result<bool> {
    let token = McpAccessToken::first_where(
        McpAccessToken::token_hash.eq(sha256(plain_token)) & McpAccessToken::broker_created.eq(true),
    )
    .await?;
    let Some(mut token) = token else {
        return Ok(false);
    };

    if token.revoked_at.is_none() {
        update!(token {
            revoked_at: laravel::now(),
        })
        .await?;
    }

    Ok(true)
}

pub async fn ensure_available() -> laravel::Result<()> {
    feature_flags::abort_if_disabled("mcp_enabled").await?;
    if configured_callback_url().is_none() {
        laravel::abort!(404);
    }

    Ok(())
}

pub fn configured_callback_url() -> Option<String> {
    let config = laravel::config();
    let url = config.section::<Puppetflow>().mcp_broker.callback_url.clone();

    Some(url).filter(|url| !url.is_empty())
}

/// The token preview shown in workspace settings: the first six and last four characters.
pub fn token_preview(plain_token: &str) -> String {
    let start: String = plain_token.chars().take(6).collect();
    let end: String = plain_token
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    format!("{start}...{end}")
}

pub fn sha256(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn eligible_workspace_query(user: &User) -> db::Builder<Workspace> {
    let mut query = Workspace::query()
        .filter(
            Workspace::id.is_in(
                db::table("workspace_mcp_settings")
                    .select(["workspace_id"])
                    .filter(col("enabled").eq(true) & col("stale").eq(false)),
            ),
        )
        .filter(Workspace::expires_at.is_null() | Workspace::expires_at.gt(laravel::now().timestamp()));
    if !is_instance_admin(user) {
        query = query.filter(
            Workspace::id.is_in(
                db::table("user_workspace")
                    .select(["workspace_id"])
                    .filter(col("user_id").eq(user.id.as_str())),
            ),
        );
    }

    query
}

fn s256_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn instance_origin() -> String {
    let url = laravel::config().app.url.clone();
    let parsed = Url::parse(&url).ok();
    let scheme = parsed.as_ref().map_or("http".to_owned(), |url| url.scheme().to_owned());
    let host = parsed
        .as_ref()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "localhost".to_owned());
    let host = if host.contains(':') {
        format!("[{}]", host.trim_matches(['[', ']']))
    } else {
        host
    };
    let port = parsed
        .as_ref()
        .and_then(Url::port)
        .map_or_else(String::new, |port| format!(":{port}"));

    format!("{}://{}{port}", scheme.to_lowercase(), host.to_lowercase())
}
