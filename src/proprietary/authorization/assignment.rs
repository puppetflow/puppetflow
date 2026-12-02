// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db::{self, col};
use laravel::validation::InvalidInput;

/// Checks that a resource's owner, scope, team and folders fit together in the workspace, failing
/// with validation errors otherwise.
pub async fn validate(
    workspace_id: &str,
    owner_id: &str,
    scope: &str,
    team_id: Option<&str>,
    folder_id: Option<&str>,
    workspace_folder_id: Option<&str>,
) -> laravel::Result<()> {
    reject(workspace_member_violation(workspace_id, owner_id).await?)?;

    if scope == "team" {
        reject(team_violation(workspace_id, owner_id, team_id).await?)?;
    }

    if let Some(folder_id) = folder_id {
        reject(personal_folder_violation(workspace_id, owner_id, scope, folder_id).await?)?;
    }

    if let Some(folder_id) = workspace_folder_id {
        reject(shared_folder_violation(workspace_id, scope, team_id, folder_id).await?)?;
    }

    Ok(())
}

/// Unlike [`validate`], the team scope doesn't require workspace membership, so that instance
/// admins who aren't members can hold team-scoped resources.
pub async fn ensure_owner_satisfies_scope(
    workspace_id: &str,
    owner_id: &str,
    scope: &str,
    team_id: Option<&str>,
) -> laravel::Result<()> {
    reject(owner_scope_violation(workspace_id, owner_id, scope, team_id).await?)
}

pub async fn owner_satisfies_scope(
    workspace_id: &str,
    owner_id: &str,
    scope: &str,
    team_id: Option<&str>,
) -> laravel::Result<bool> {
    Ok(owner_scope_violation(workspace_id, owner_id, scope, team_id)
        .await?
        .is_none())
}

struct Violation {
    field: &'static str,
    message: &'static str,
}

fn reject(violation: Option<Violation>) -> laravel::Result<()> {
    match violation {
        Some(Violation { field, message }) => Err(InvalidInput::new().with(field, message).into()),
        None => Ok(()),
    }
}

async fn owner_scope_violation(
    workspace_id: &str,
    owner_id: &str,
    scope: &str,
    team_id: Option<&str>,
) -> laravel::Result<Option<Violation>> {
    if scope == "team" {
        return team_violation(workspace_id, owner_id, team_id).await;
    }

    workspace_member_violation(workspace_id, owner_id).await
}

async fn workspace_member_violation(workspace_id: &str, owner_id: &str) -> laravel::Result<Option<Violation>> {
    let is_member = db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").eq(owner_id))
        .exists()
        .await?;

    Ok((!is_member).then_some(Violation {
        field: "owner_id",
        message: "The owner must be a member of this workspace.",
    }))
}

async fn team_violation(
    workspace_id: &str,
    owner_id: &str,
    team_id: Option<&str>,
) -> laravel::Result<Option<Violation>> {
    let Some(team_id) = team_id else {
        return Ok(Some(Violation {
            field: "team_id",
            message: "A team must be selected for team scope.",
        }));
    };

    let team_in_workspace = db::table("workspace_teams")
        .filter(col("id").eq(team_id))
        .filter(col("workspace_id").eq(workspace_id))
        .exists()
        .await?;
    if !team_in_workspace {
        return Ok(Some(Violation {
            field: "team_id",
            message: "The selected team must belong to this workspace.",
        }));
    }

    // Instance admins may be assigned any team of the workspace without being a member of it.
    let owner_is_instance_admin = db::table("users")
        .filter(col("id").eq(owner_id))
        .filter(col("role").eq("admin"))
        .exists()
        .await?;
    if owner_is_instance_admin {
        return Ok(None);
    }

    let is_team_member = db::table("team_user")
        .filter(col("team_id").eq(team_id))
        .filter(col("user_id").eq(owner_id))
        .exists()
        .await?;

    Ok((!is_team_member).then_some(Violation {
        field: "team_id",
        message: "The selected team must belong to this workspace and include the owner.",
    }))
}

async fn personal_folder_violation(
    workspace_id: &str,
    owner_id: &str,
    scope: &str,
    folder_id: &str,
) -> laravel::Result<Option<Violation>> {
    let is_valid = scope == "owner"
        && db::table("folders")
            .filter(col("id").eq(folder_id))
            .filter(col("workspace_id").eq(workspace_id))
            .filter(col("owner_id").eq(owner_id))
            .filter(col("is_shared").eq(false))
            .filter(col("team_id").is_null())
            .exists()
            .await?;

    Ok((!is_valid).then_some(Violation {
        field: "folder_id",
        message: "The selected folder must be a personal folder owned by the target owner in this workspace.",
    }))
}

async fn shared_folder_violation(
    workspace_id: &str,
    scope: &str,
    team_id: Option<&str>,
    folder_id: &str,
) -> laravel::Result<Option<Violation>> {
    let team_condition = match (scope, team_id) {
        ("workspace", _) => Some(col("team_id").is_null()),
        ("team", Some(team_id)) => Some(col("team_id").eq(team_id)),
        _ => None,
    };

    let is_valid = match team_condition {
        Some(team_condition) => {
            db::table("folders")
                .filter(col("id").eq(folder_id))
                .filter(col("workspace_id").eq(workspace_id))
                .filter(col("is_shared").eq(true))
                .filter(team_condition)
                .exists()
                .await?
        }
        None => false,
    };

    Ok((!is_valid).then_some(Violation {
        field: "workspace_folder_id",
        message: "The selected folder must match the target workspace or team scope.",
    }))
}
