// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::BTreeMap;

use laravel::db::{self, col};
use laravel::model::update;
use laravel::prelude::*;

use laravel::validation::InvalidInput;

use crate::models::{
    Flow, Folder, McpCredential, MediaAsset, MediaFolder, User, UserVariable, Workspace, WorkspaceProxy,
};
use crate::proprietary::models::WorkspaceTeam;
use crate::services::workspace::authorizer::{self, WorkspaceAbility};
use crate::services::workspace::{cascade, rows, rules, store};

pub async fn add_members(
    team: &WorkspaceTeam,
    user_ids: &[String],
    workspace_role: Option<&str>,
    actor: Option<&User>,
) -> laravel::Result<()> {
    mutate_members(team, user_ids, workspace_role, actor, false).await
}

/// Makes `user_ids` the team's exact members; removed members lose their team-scoped resources.
pub async fn replace_members(
    team: &WorkspaceTeam,
    user_ids: &[String],
    workspace_role: Option<&str>,
    actor: Option<&User>,
) -> laravel::Result<()> {
    mutate_members(team, user_ids, workspace_role, actor, true).await
}

/// Deletes the team after moving its flows, credentials and variables back to their owners and
/// removing its folders. Fails while the team still owns proxies.
pub async fn delete_team(team: WorkspaceTeam) -> laravel::Result<()> {
    if WorkspaceProxy::query()
        .filter(WorkspaceProxy::team_id.eq(&team.id))
        .exists()
        .await?
    {
        return Err(InvalidInput::new()
            .with(
                "team",
                "This team owns one or more proxies. Reassign or delete those proxies before deleting the team.",
            )
            .into());
    }

    update!(Flow::query().filter(Flow::team_id.eq(&team.id)) {
        team_id: None::<String>,
        visibility: "owner",
        workspace_folder_id: None::<String>,
    })
    .await?;
    update!(McpCredential::query().filter(McpCredential::team_id.eq(&team.id)) {
        team_id: None::<String>,
        scope: "user",
    })
    .await?;
    update!(UserVariable::query().filter(UserVariable::team_id.eq(&team.id)) {
        team_id: None::<String>,
        scope: "user",
    })
    .await?;

    let folders = Folder::query().filter(Folder::team_id.eq(&team.id)).get().await?;
    for folder in folders {
        cascade::delete_folder(folder).await?;
    }

    cascade::delete_team(team).await
}

/// Makes `team_ids` the user's exact teams across every workspace.
pub async fn replace_user_teams(
    user: &User,
    team_ids: &[String],
    workspace_role: Option<&str>,
    actor: Option<&User>,
) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let team_ids = rules::ids(team_ids);
        let workspace_role = workspace_role.map(rules::role).transpose()?;
        let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
        let locked_actor = rows::find(&locked, actor_id(actor));
        let teams = WorkspaceTeam::query()
            .filter(WorkspaceTeam::id.is_in(&team_ids))
            .get()
            .await?;
        if teams.len() != team_ids.len() {
            laravel::abort!(404);
        }

        let current_teams = team_memberships(col("user_id").eq(user.id.as_str())).await?;
        let workspace_ids: Vec<String> = teams
            .iter()
            .map(|team| team.workspace_id.clone())
            .chain(current_teams.iter().map(|(_, workspace_id)| workspace_id.clone()))
            .filter(|id| !id.is_empty())
            .collect();
        let workspace_ids = rules::ids(&workspace_ids);
        let locked_workspaces = rows::workspaces(&as_options(&workspace_ids)).await?;

        for locked_workspace in &locked_workspaces {
            let current_role = store::role(&locked_workspace.id, &user.id).await?;
            authorizer::membership(locked_actor, locked_workspace, workspace_role, current_role.as_deref()).await?;
        }

        let locked_teams = lock_teams(&team_ids, None).await?;
        if locked_teams.len() != team_ids.len() {
            laravel::abort!(404);
        }

        for locked_team in &locked_teams {
            let locked_workspace = locked_workspaces
                .iter()
                .find(|workspace| workspace.id == locked_team.workspace_id)
                .or_abort(404)?;
            ensure_membership(locked_workspace, &user.id, workspace_role).await?;
            store::insert_team(&locked_team.id, &locked_workspace.id, &user.id).await?;
        }

        let removed_ids: Vec<String> = current_teams
            .into_iter()
            .map(|(team_id, _)| team_id)
            .filter(|team_id| !team_id.is_empty() && !team_ids.contains(team_id))
            .collect();
        if !removed_ids.is_empty() {
            reassign_removed_resources(std::slice::from_ref(&user.id), &removed_ids).await?;
            db::table("team_user")
                .filter(col("user_id").eq(user.id.as_str()))
                .filter(col("team_id").is_in(&removed_ids))
                .delete()
                .await?;
        }

        Ok(())
    })
    .await
}

/// Makes `team_ids` the user's exact teams within one workspace.
pub async fn replace_user_teams_for_workspace(
    workspace: &Workspace,
    user: &User,
    team_ids: &[String],
    workspace_role: Option<&str>,
    actor: Option<&User>,
) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let team_ids = rules::ids(team_ids);
        let workspace_role = workspace_role.map(rules::role).transpose()?;
        let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
        let locked_workspace = rows::workspace(&workspace.id).await?;
        let locked_actor = rows::find(&locked, actor_id(actor));
        let current_role = store::role(&locked_workspace.id, &user.id).await?;
        authorizer::membership(
            locked_actor,
            &locked_workspace,
            workspace_role,
            workspace_role.and(current_role.as_deref()),
        )
        .await?;
        let locked_teams = lock_teams(&team_ids, Some(&locked_workspace.id)).await?;
        if locked_teams.len() != team_ids.len() {
            laravel::abort!(404);
        }

        if !team_ids.is_empty() || workspace_role.is_some() {
            ensure_membership(&locked_workspace, &user.id, workspace_role).await?;
        }

        let current_team_ids: Vec<String> = team_memberships(
            col("workspace_id").eq(locked_workspace.id.as_str()) & col("user_id").eq(user.id.as_str()),
        )
        .await?
        .into_iter()
        .map(|(team_id, _)| team_id)
        .filter(|team_id| !team_id.is_empty())
        .collect();
        let removed_ids: Vec<String> = current_team_ids
            .into_iter()
            .filter(|team_id| !team_ids.contains(team_id))
            .collect();
        reassign_removed_resources(std::slice::from_ref(&user.id), &removed_ids).await?;
        db::table("team_user")
            .filter(col("workspace_id").eq(locked_workspace.id.as_str()))
            .filter(col("user_id").eq(user.id.as_str()))
            .delete()
            .await?;

        for locked_team in &locked_teams {
            store::insert_team(&locked_team.id, &locked_workspace.id, &user.id).await?;
        }

        Ok(())
    })
    .await
}

async fn mutate_members(
    team: &WorkspaceTeam,
    user_ids: &[String],
    workspace_role: Option<&str>,
    actor: Option<&User>,
    replace: bool,
) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let user_ids = rules::ids(user_ids);
        let workspace_role = workspace_role.map(rules::role).transpose()?;
        let mut lock_ids = vec![actor_id(actor)];
        lock_ids.extend(as_options(&user_ids));
        let locked = rows::users(&lock_ids).await?;
        if user_ids
            .iter()
            .any(|user_id| !locked.iter().any(|user| &user.id == user_id))
        {
            laravel::abort!(404);
        }

        let locked_workspace = rows::workspace(&team.workspace_id).await?;
        let locked_team = WorkspaceTeam::query()
            .filter(WorkspaceTeam::id.eq(&team.id))
            .filter(WorkspaceTeam::workspace_id.eq(&locked_workspace.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        let current_user_ids: Vec<String> = db::table("team_user")
            .filter(col("team_id").eq(locked_team.id.as_str()))
            .pluck("user_id")
            .await?
            .into_iter()
            .filter(|id: &String| !id.is_empty())
            .collect();
        let added: Vec<String> = user_ids
            .iter()
            .filter(|id| !current_user_ids.contains(id))
            .cloned()
            .collect();
        let affected_user_ids: Vec<String> = if replace {
            let mut affected = added;
            for id in current_user_ids.iter().filter(|id| !user_ids.contains(id)) {
                if !affected.contains(id) {
                    affected.push(id.clone());
                }
            }
            affected
        } else {
            added
        };
        let roles_by_user = workspace_roles(&locked_workspace.id, &affected_user_ids).await?;
        let affected_roles: Vec<Option<String>> = affected_user_ids
            .iter()
            .map(|user_id| roles_by_user.get(user_id).cloned())
            .collect();
        let locked_actor = rows::find(&locked, actor_id(actor));
        authorizer::team_membership(
            locked_actor,
            &locked_workspace,
            &locked_team,
            workspace_role,
            &affected_roles,
            false,
        )
        .await?;

        let current_roles = workspace_roles(&locked_workspace.id, &user_ids).await?;
        if workspace_role.is_some() && current_roles.values().any(|role| role == "admin") {
            authorizer::workspace(locked_actor, WorkspaceAbility::Update, &locked_workspace).await?;
        }

        for user_id in &user_ids {
            ensure_membership(&locked_workspace, user_id, workspace_role).await?;
            store::insert_team(&locked_team.id, &locked_workspace.id, user_id).await?;
        }

        if replace {
            let removed: Vec<String> = current_user_ids
                .into_iter()
                .filter(|id| !user_ids.contains(id))
                .collect();
            reassign_removed_resources(&removed, std::slice::from_ref(&locked_team.id)).await?;
            let mut query = db::table("team_user").filter(col("team_id").eq(locked_team.id.as_str()));
            if !user_ids.is_empty() {
                query = query.filter(col("user_id").is_not_in(&user_ids));
            }
            query.delete().await?;
        }

        Ok(())
    })
    .await
}

/// Team-scoped resources must not keep an owner who no longer belongs to the team.
async fn reassign_removed_resources(user_ids: &[String], team_ids: &[String]) -> laravel::Result<()> {
    if user_ids.is_empty() || team_ids.is_empty() {
        return Ok(());
    }

    update!(MediaFolder::query()
        .filter(MediaFolder::team_id.is_in(team_ids))
        .filter(MediaFolder::user_id.is_in(user_ids)) {
        visibility: "owner",
        team_id: None::<String>,
    })
    .await?;
    update!(MediaAsset::query()
        .filter(MediaAsset::team_id.is_in(team_ids))
        .filter(MediaAsset::user_id.is_in(user_ids)) {
        visibility: "owner",
        team_id: None::<String>,
    })
    .await?;
    update!(McpCredential::query()
        .filter(McpCredential::team_id.is_in(team_ids))
        .filter(McpCredential::user_id.is_in(user_ids)) {
        scope: "user",
        team_id: None::<String>,
    })
    .await?;
    update!(UserVariable::query()
        .filter(UserVariable::team_id.is_in(team_ids))
        .filter(UserVariable::user_id.is_in(user_ids)) {
        scope: "user",
        team_id: None::<String>,
    })
    .await?;

    Ok(())
}

async fn ensure_membership(workspace: &Workspace, user_id: &str, role: Option<&str>) -> laravel::Result<()> {
    let current_role = store::role(&workspace.id, user_id).await?;

    if let (Some(current_role), Some(role)) = (current_role.as_deref(), role)
        && current_role != role
    {
        rules::owner_remains_admin(workspace, user_id, Some(role))?;
        rules::admin_change_is_safe(&workspace.id, user_id, Some(current_role), Some(role)).await?;
    }

    store::ensure(&workspace.id, user_id, role).await
}

async fn lock_teams(team_ids: &[String], workspace_id: Option<&str>) -> laravel::Result<Vec<WorkspaceTeam>> {
    let mut query = WorkspaceTeam::query().filter(WorkspaceTeam::id.is_in(team_ids));
    if let Some(workspace_id) = workspace_id {
        query = query.filter(WorkspaceTeam::workspace_id.eq(workspace_id));
    }

    query.order_by(WorkspaceTeam::id.asc()).lock_for_update().get().await
}

/// Team memberships as (team id, workspace id).
async fn team_memberships(condition: db::Condition) -> laravel::Result<Vec<(String, String)>> {
    #[derive(db::FromRow)]
    struct TeamMembership {
        team_id: String,
        workspace_id: String,
    }

    let rows: Vec<TeamMembership> = db::table("team_user")
        .select(["team_id", "workspace_id"])
        .filter(condition)
        .get()
        .await?;

    Ok(rows.into_iter().map(|row| (row.team_id, row.workspace_id)).collect())
}

async fn workspace_roles(workspace_id: &str, user_ids: &[String]) -> laravel::Result<BTreeMap<String, String>> {
    #[derive(db::FromRow)]
    struct Membership {
        user_id: String,
        role: String,
    }

    if user_ids.is_empty() {
        return Ok(BTreeMap::new());
    }

    let rows: Vec<Membership> = db::table("user_workspace")
        .select(["user_id", "role"])
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").is_in(user_ids))
        .get()
        .await?;

    Ok(rows.into_iter().map(|row| (row.user_id, row.role)).collect())
}

fn actor_id(actor: Option<&User>) -> Option<&str> {
    actor.map(|actor| actor.id.as_str())
}

fn as_options(ids: &[String]) -> Vec<Option<&str>> {
    ids.iter().map(|id| Some(id.as_str())).collect()
}
