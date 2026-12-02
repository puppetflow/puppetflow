use laravel::axum::extract::FromRequestParts;
use laravel::axum::http::request::Parts;
use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::model::update;
use laravel::prelude::*;
use serde_json::json;
use sha2::{Digest, Sha256};

use super::bearer_user;
use crate::models::{McpAccessToken, McpOauthConnection, User, Workspace, WorkspaceMcpSetting};
use crate::proprietary::authorization::{is_instance_admin, workspace_is_expired};
use crate::proprietary::services::feature_flags;
use crate::services::auth::identity;

/// The workspace an MCP request works in, with its MCP settings and the credential that opened it.
#[derive(Clone, Debug)]
pub struct McpAccess {
    pub access_token: Option<McpAccessToken>,
    pub oauth_connection: Option<McpOauthConnection>,
    pub workspace: Workspace,
    pub setting: WorkspaceMcpSetting,
    /// `mcp.artifacts.download`, `mcp.oauth.artifacts.download` or `mcp.instance.artifacts.download`.
    pub artifact_route_name: &'static str,
    /// Where this endpoint's routes are mounted, such as `/api/mcp-server`.
    pub server_path: String,
}

impl<S: Send + Sync> FromRequestParts<S> for McpAccess {
    type Rejection = laravel::Error;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> laravel::Result<Self> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(|| laravel::Error::msg("the route has no MCP access: add `authenticate_mcp_token`"))
    }
}

/// Authenticates workspace MCP clients with an `Authorization: Bearer` MCP access token.
#[middleware]
pub async fn authenticate_mcp_token(mut request: Request, next: Next) -> laravel::Result<Response> {
    if !feature_flags::enabled("mcp_enabled").await? {
        return Ok(rejection(StatusCode::FORBIDDEN, "MCP is disabled for this instance."));
    }

    let Some(token) = request.bearer_token().filter(|token| !token.is_empty()) else {
        return Ok(rejection(StatusCode::UNAUTHORIZED, "MCP token required."));
    };

    let access_token = McpAccessToken::first_where(
        McpAccessToken::token_hash.eq(hex::encode(Sha256::digest(token)))
            & McpAccessToken::revoked_at.is_null()
            & McpAccessToken::stale.eq(false),
    )
    .await?;
    let Some(mut access_token) = access_token else {
        return Ok(rejection(StatusCode::UNAUTHORIZED, "Invalid MCP token."));
    };

    let workspace = Workspace::find(access_token.workspace_id.clone()).await?;
    let user = User::find(access_token.user_id.clone()).await?;
    let (Some(workspace), Some(user)) = (workspace, user) else {
        return Ok(rejection(StatusCode::UNAUTHORIZED, "Invalid MCP token."));
    };

    if !is_instance_admin(&user) && workspace_is_expired(&workspace) {
        return Ok(rejection(StatusCode::FORBIDDEN, "This workspace has expired."));
    }

    let setting = WorkspaceMcpSetting::first_where(WorkspaceMcpSetting::workspace_id.eq(&workspace.id)).await?;
    let Some(setting) = setting.filter(|setting| !setting.stale && setting.enabled) else {
        return Ok(rejection(StatusCode::FORBIDDEN, "MCP is disabled for this workspace."));
    };

    if !is_instance_admin(&user) && !identity::belongs_to_workspace(&user, &workspace.id).await? {
        return Ok(rejection(StatusCode::FORBIDDEN, "Workspace access revoked."));
    }

    update!(access_token {
        last_used_at: Some(laravel::now().timestamp()),
    })
    .await?;

    request.extensions_mut().insert(McpAccess {
        access_token: Some(access_token),
        oauth_connection: None,
        workspace,
        setting,
        artifact_route_name: "mcp.artifacts.download",
        server_path: "/api/mcp-server".to_owned(),
    });

    bearer_user::authenticate_as(user, request, next).await
}

pub(super) fn rejection(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}
