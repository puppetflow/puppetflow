use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::json;

use super::bearer_user;
use super::mcp_tokens::{McpAccess, rejection};
use crate::models::{McpOauthClient, McpOauthConnection, McpOauthWorkspaceGrant, User, Workspace, WorkspaceMcpSetting};
use crate::proprietary::authorization::{is_instance_admin, workspace_is_expired};
use crate::proprietary::services::feature_flags;
use crate::services::auth::identity;
use crate::services::mcp::passport::{self, AccessTokenClaims};

/// OAuth bearer authentication for the MCP endpoints. The workspace comes from the route
/// (workspace endpoint) or from the grant recorded at authorization time (instance `/mcp`).
#[middleware]
pub async fn authenticate_mcp_oauth(mut request: Request, next: Next) -> laravel::Result<Response> {
    if !feature_flags::enabled("mcp_enabled").await? {
        return Ok(rejection(StatusCode::FORBIDDEN, "MCP is disabled for this instance."));
    }

    let route_reference = request.route("workspace").map(str::to_owned);
    let route_workspace = match &route_reference {
        Some(reference) => match find_workspace(reference).await? {
            Some(workspace) => Some(workspace),
            None => return Ok(rejection(StatusCode::NOT_FOUND, "Workspace not found.")),
        },
        None => None,
    };

    let Some((user, token)) = bearer_user(&request).await? else {
        return Ok(challenge(
            &request,
            route_reference.as_deref(),
            "OAuth access token required.",
        ));
    };
    if !token.can("mcp") {
        return Ok(rejection(
            StatusCode::FORBIDDEN,
            "OAuth token is missing the mcp scope.",
        ));
    }
    let client_id = Uuid::parse_str(&token.client_id).ok();

    let workspace = match route_workspace {
        Some(workspace) => Some(workspace),
        None => match client_id {
            Some(client_id) => {
                let grant = McpOauthWorkspaceGrant::first_where(
                    McpOauthWorkspaceGrant::user_id.eq(&user.id)
                        & McpOauthWorkspaceGrant::oauth_client_id.eq(client_id),
                )
                .await?;
                match grant {
                    Some(grant) => Workspace::find(grant.workspace_id).await?,
                    None => None,
                }
            }
            None => None,
        },
    };
    let Some(workspace) = workspace else {
        return Ok(rejection(
            StatusCode::FORBIDDEN,
            "No workspace was selected for this OAuth client.",
        ));
    };

    if !is_instance_admin(&user) && workspace_is_expired(&workspace) {
        return Ok(rejection(StatusCode::FORBIDDEN, "This workspace has expired."));
    }
    if !is_instance_admin(&user) && !identity::belongs_to_workspace(&user, &workspace.id).await? {
        return Ok(rejection(StatusCode::FORBIDDEN, "Workspace access revoked."));
    }

    let setting = WorkspaceMcpSetting::first_where(WorkspaceMcpSetting::workspace_id.eq(&workspace.id)).await?;
    let Some(setting) = setting.filter(|setting| !setting.stale && setting.enabled) else {
        return Ok(rejection(StatusCode::FORBIDDEN, "MCP is disabled for this workspace."));
    };

    let Some(client_id) = client_id else {
        return Ok(rejection(StatusCode::FORBIDDEN, "OAuth client is unavailable."));
    };
    let client_workspace = if route_reference.is_none() {
        McpOauthClient::workspace_id.is_null()
    } else {
        McpOauthClient::workspace_id.eq(&workspace.id)
    };
    let available = McpOauthClient::query()
        .filter(
            client_workspace
                & McpOauthClient::oauth_client_id.eq(client_id)
                & McpOauthClient::revoked_at.is_null()
                & McpOauthClient::stale.eq(false),
        )
        .exists()
        .await?;
    if !available {
        return Ok(rejection(StatusCode::FORBIDDEN, "OAuth client is unavailable."));
    }

    let client_name = passport::find_client(&token.client_id)
        .await?
        .map_or_else(|| "OAuth client".to_owned(), |client| client.name);
    let connection = McpOauthConnection::update_or_create(
        McpOauthConnection::oauth_access_token_id.eq(&token.id),
        create!(McpOauthConnection {
            workspace_id: &workspace.id,
            user_id: &user.id,
            oauth_client_id: client_id,
            client_name: client_name,
            last_used_at: laravel::now(),
            revoked_at: None,
            ..
        }),
    )
    .await?;

    let (artifact_route_name, server_path) = match &route_reference {
        Some(reference) => (
            "mcp.oauth.artifacts.download",
            format!("/api/workspaces/{}/mcp-server", urlencoding::encode(reference)),
        ),
        None => ("mcp.instance.artifacts.download", "/mcp".to_owned()),
    };
    request.extensions_mut().insert(McpAccess {
        access_token: None,
        oauth_connection: Some(connection),
        workspace,
        setting,
        artifact_route_name,
        server_path,
    });

    bearer_user::authenticate_as(user, request, next).await
}

/// The user and verified access token behind the request's bearer token, as the API guard reads them.
async fn bearer_user(request: &Request) -> laravel::Result<Option<(User, AccessTokenClaims)>> {
    let Some(jwt) = request.bearer_token().map(str::trim).filter(|token| !token.is_empty()) else {
        return Ok(None);
    };
    let Some(token) = passport::token::verify(jwt)? else {
        return Ok(None);
    };
    if passport::is_access_token_revoked(&token.id).await? {
        return Ok(None);
    }
    let client = passport::find_client(&token.client_id).await?;
    if client.is_none_or(|client| client.revoked) || token.user_id.is_empty() {
        return Ok(None);
    }

    Ok(User::find(token.user_id.clone()).await?.map(|user| (user, token)))
}

async fn find_workspace(reference: &str) -> laravel::Result<Option<Workspace>> {
    match Workspace::first_where(Workspace::id.eq(reference)).await? {
        Some(workspace) => Ok(Some(workspace)),
        None => Workspace::first_where(Workspace::lookup_key.eq(reference)).await,
    }
}

fn challenge(request: &Request, route_reference: Option<&str>, description: &str) -> Response {
    let resource_path = match route_reference {
        Some(reference) => format!("/api/workspaces/{}/mcp-server/http", urlencoding::encode(reference)),
        None => "/mcp".to_owned(),
    };
    let metadata_url = format!(
        "{}/.well-known/oauth-protected-resource{resource_path}",
        request.origin()
    );

    (
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "invalid_token",
            "error_description": description,
        })),
    )
        .into_response()
        .with_header(
            "www-authenticate",
            format!("Bearer resource_metadata=\"{metadata_url}\", scope=\"mcp\""),
        )
}
