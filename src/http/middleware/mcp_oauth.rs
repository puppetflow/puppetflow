use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;
use serde_json::json;

use super::mcp_tokens::rejection;
use crate::models::Workspace;
use crate::proprietary::services::feature_flags;

/// OAuth bearer authentication for the instance and workspace MCP endpoints. OAuth access tokens
/// aren't issued yet, so every request gets the OAuth challenge.
#[middleware]
pub async fn authenticate_mcp_oauth(request: Request, _next: Next) -> laravel::Result<Response> {
    if !feature_flags::enabled("mcp_enabled").await? {
        return Ok(rejection(StatusCode::FORBIDDEN, "MCP is disabled for this instance."));
    }

    let resource_path = match request.route("workspace") {
        Some(reference) => {
            let workspace = Workspace::first_where(Workspace::id.eq(reference)).await?;
            let workspace = match workspace {
                Some(workspace) => Some(workspace),
                None => Workspace::first_where(Workspace::lookup_key.eq(reference)).await?,
            };
            if workspace.is_none() {
                return Ok(rejection(StatusCode::NOT_FOUND, "Workspace not found."));
            }

            format!("/api/workspaces/{}/mcp-server/http", urlencoding::encode(reference))
        }
        None => "/mcp".to_owned(),
    };
    let metadata_url = format!(
        "{}/.well-known/oauth-protected-resource{resource_path}",
        request.origin()
    );

    Ok((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "invalid_token",
            "error_description": "OAuth access token required.",
        })),
    )
        .into_response()
        .with_header(
            "www-authenticate",
            format!("Bearer resource_metadata=\"{metadata_url}\", scope=\"mcp\""),
        ))
}
