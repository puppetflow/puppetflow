use laravel::db::{self, col, values};

use crate::models::{User, WorkspaceInvitation};
use crate::services::auth::identity;

pub async fn role(workspace_id: &str, user_id: &str) -> laravel::Result<Option<String>> {
    identity::membership_role(workspace_id, user_id).await
}

pub async fn insert(workspace_id: &str, user_id: &str, role: &str) -> laravel::Result<()> {
    identity::insert_membership(workspace_id, user_id, role).await
}

pub async fn upsert(workspace_id: &str, user_id: &str, role: &str) -> laravel::Result<()> {
    identity::upsert_membership(workspace_id, user_id, role).await
}

pub async fn update_role(workspace_id: &str, user_id: &str, role: &str) -> laravel::Result<()> {
    db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").eq(user_id))
        .update(values! {
            role: role,
            updated_at: laravel::now().timestamp(),
        })
        .await?;

    delete_invitation(workspace_id, user_id).await
}

pub async fn delete(workspace_id: &str, user_id: &str) -> laravel::Result<()> {
    delete_teams_for_workspace(user_id, workspace_id).await?;
    delete_invitation(workspace_id, user_id).await?;
    db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").eq(user_id))
        .delete()
        .await?;

    Ok(())
}

/// Adds the membership, or changes its role when `role` differs from the current one.
pub async fn ensure(workspace_id: &str, user_id: &str, role: Option<&str>) -> laravel::Result<()> {
    match self::role(workspace_id, user_id).await? {
        None => insert(workspace_id, user_id, role.unwrap_or("member")).await,
        Some(current) if role.is_some_and(|role| role != current) => {
            update_role(workspace_id, user_id, role.unwrap_or_default()).await
        }
        Some(_) => delete_invitation(workspace_id, user_id).await,
    }
}

pub async fn insert_team(team_id: &str, workspace_id: &str, user_id: &str) -> laravel::Result<()> {
    identity::insert_team_membership(team_id, workspace_id, user_id).await
}

pub async fn delete_teams_for_workspace(user_id: &str, workspace_id: &str) -> laravel::Result<()> {
    db::table("team_user")
        .filter(col("user_id").eq(user_id))
        .filter(col("workspace_id").eq(workspace_id))
        .delete()
        .await?;

    Ok(())
}

async fn delete_invitation(workspace_id: &str, user_id: &str) -> laravel::Result<()> {
    let email: Option<String> = User::query().filter(User::id.eq(user_id)).value(User::email).await?;
    let Some(email) = email.filter(|email| !email.is_empty()) else {
        return Ok(());
    };

    WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::workspace_id.eq(workspace_id))
        .filter(db::raw!("LOWER(email) = LOWER({email})"))
        .delete()
        .await?;

    Ok(())
}
