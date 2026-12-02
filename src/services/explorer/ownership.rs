use std::collections::HashMap;

use laravel::db::{self, col};
use laravel::validation::InvalidInput;

use crate::models::User;
use crate::proprietary::authorization::scope;
use crate::proprietary::models::WorkspaceTeam;

/// The owner a request asks for, or `fallback_user_id` without one. Changing the owner requires
/// the right to transfer ownership, and the new owner must be a workspace member.
pub async fn resolve_owner_id(
    actor: &User,
    workspace_id: &str,
    fallback_user_id: &str,
    requested: Option<&str>,
    key: &str,
) -> laravel::Result<String> {
    let Some(target_id) = requested else {
        return Ok(fallback_user_id.to_owned());
    };

    if target_id != fallback_user_id {
        scope::authorize_ownership_change(actor, workspace_id, fallback_user_id).await?;
    }

    if !is_workspace_member(workspace_id, target_id).await? {
        return Err(InvalidInput::new()
            .with(key, "The selected user is not a member of this workspace.")
            .into());
    }

    Ok(target_id.to_owned())
}

pub async fn is_workspace_member(workspace_id: &str, user_id: &str) -> laravel::Result<bool> {
    db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").eq(user_id))
        .exists()
        .await
}

/// The workspace role of each owner, for the frontend to decide who may change ownership.
pub async fn owner_workspace_roles(
    workspace_id: &str,
    owner_ids: impl IntoIterator<Item = String>,
) -> laravel::Result<HashMap<String, String>> {
    let mut owner_ids: Vec<String> = owner_ids.into_iter().filter(|id| !id.is_empty()).collect();
    owner_ids.sort();
    owner_ids.dedup();
    if owner_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let rows: Vec<(String, String)> = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").is_in(owner_ids))
        .select(["user_id", "role"])
        .get::<(String, String)>()
        .await?;

    Ok(rows.into_iter().collect())
}

pub fn role_of(roles: &HashMap<String, String>, owner_id: Option<&str>) -> String {
    owner_id
        .and_then(|owner_id| roles.get(owner_id))
        .cloned()
        .unwrap_or_else(|| "member".to_owned())
}

pub async fn owner_workspace_role(owner_id: &str, workspace_id: &str) -> laravel::Result<String> {
    let role = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").eq(owner_id))
        .value::<String>("role")
        .await?;

    Ok(role.unwrap_or_else(|| "member".to_owned()))
}

/// The team with this ID in the workspace, failing validation when there is none.
pub async fn resolve_workspace_team_id(id: Option<&str>, workspace_id: &str) -> laravel::Result<Option<String>> {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };

    let team_id = WorkspaceTeam::query()
        .filter(WorkspaceTeam::workspace_id.eq(workspace_id))
        .filter(WorkspaceTeam::id.eq(id))
        .value(WorkspaceTeam::id)
        .await?;

    match team_id {
        Some(team_id) => Ok(Some(team_id)),
        None => Err(InvalidInput::new()
            .with("team_id", "The selected team is invalid.")
            .into()),
    }
}
