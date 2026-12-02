use laravel::db;
use laravel::model::create;

use super::passport::{self, Client};
use crate::models::{McpOauthClient, User, Workspace};

/// Registers a public OAuth client for MCP. Without a workspace the client is instance-level: the
/// user picks the workspace during authorization.
pub async fn create(
    workspace: Option<&Workspace>,
    name: &str,
    redirect_uris: &[String],
    owner: Option<&User>,
    dynamically_registered: bool,
) -> laravel::Result<(Client, McpOauthClient)> {
    let workspace_id = workspace.map(|workspace| workspace.id.clone());
    let owner_id = owner.map(|owner| owner.id.clone());

    db::transaction(async |_| {
        let (client, _) =
            passport::create_authorization_code_client(name, redirect_uris, false, owner_id.as_deref()).await?;
        let registration = create!(McpOauthClient {
            workspace_id: workspace_id.clone(),
            user_id: owner_id.clone(),
            oauth_client_id: client.id,
            name: name,
            redirect_uri: redirect_uris.join(", "),
            dynamically_registered: dynamically_registered,
        })
        .await?;

        Ok((client, registration))
    })
    .await
}
