use std::collections::BTreeMap;

use laravel::db::{self, col};
use laravel::validation::InvalidInput;

use crate::models::Workspace;

const ROLES: [&str; 3] = ["admin", "manager", "member"];

pub fn role(role: &str) -> laravel::Result<&'static str> {
    ROLES.into_iter().find(|candidate| *candidate == role).ok_or_else(|| {
        InvalidInput::new()
            .with("role", "The role must be admin, manager, or member.")
            .into()
    })
}

pub fn owner_remains_admin(workspace: &Workspace, user_id: &str, next_role: Option<&str>) -> laravel::Result<()> {
    if workspace.owner_id == user_id && next_role != Some("admin") {
        return Err(InvalidInput::new()
            .with("role", "A workspace owner must remain an administrator.")
            .into());
    }

    Ok(())
}

pub async fn admin_change_is_safe(
    workspace_id: &str,
    user_id: &str,
    current_role: Option<&str>,
    next_role: Option<&str>,
) -> laravel::Result<()> {
    if current_role != Some("admin") || next_role == Some("admin") {
        return Ok(());
    }

    let other_admin_exists = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").ne(user_id))
        .filter(col("role").eq("admin"))
        .exists()
        .await?;
    if !other_admin_exists {
        return Err(InvalidInput::new()
            .with("role", "Cannot remove or demote the last workspace administrator.")
            .into());
    }

    Ok(())
}

pub fn ids(ids: &[String]) -> Vec<String> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();

    ids
}

/// Workspace memberships keyed by workspace id, with validated roles, in id order.
pub fn memberships(memberships: &[(String, String)]) -> laravel::Result<BTreeMap<String, &'static str>> {
    let mut normalized = BTreeMap::new();
    for (workspace_id, membership_role) in memberships {
        if workspace_id.is_empty() {
            return Err(InvalidInput::new()
                .with("workspaces", "Workspace memberships must be keyed by workspace ID.")
                .into());
        }
        normalized.insert(workspace_id.clone(), role(membership_role)?);
    }

    Ok(normalized)
}
