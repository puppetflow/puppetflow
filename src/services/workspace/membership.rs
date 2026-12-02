use std::collections::BTreeMap;

use laravel::db::{self, col};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::models::{User, Workspace};
use crate::proprietary::authorization::is_instance_admin;
use crate::services::workspace::authorizer::{self, unauthorized};
use crate::services::workspace::{rows, rules, store};

/// Adds `user` to the workspace with `role`, failing when they already belong to it.
pub async fn attach(workspace: &Workspace, user: &User, role: &str, actor: Option<&User>) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let role = rules::role(role)?;
        let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
        let locked_workspace = rows::workspace(&workspace.id).await?;
        authorizer::membership(
            rows::find(&locked, actor_id(actor)),
            &locked_workspace,
            Some(role),
            None,
        )
        .await?;

        if store::role(&locked_workspace.id, &user.id).await?.is_some() {
            return Err(InvalidInput::new()
                .with("user", "This user is already a member of this workspace.")
                .into());
        }

        store::insert(&locked_workspace.id, &user.id, role).await
    })
    .await
}

pub async fn change_role(
    workspace: &Workspace,
    user: &User,
    role: &str,
    actor: Option<&User>,
    can_create_workspace: Option<bool>,
) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let role = rules::role(role)?;
        let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
        let locked_workspace = rows::workspace(&workspace.id).await?;
        let mut locked_user = rows::find(&locked, Some(&user.id)).cloned().or_abort(404)?;
        let locked_actor = rows::find(&locked, actor_id(actor));
        let current_role = store::role(&locked_workspace.id, &locked_user.id)
            .await?
            .or_abort(404)?;

        authorizer::membership(locked_actor, &locked_workspace, Some(role), Some(&current_role)).await?;
        assert_instance_admin_untouchable(locked_actor, &locked_user)?;
        rules::owner_remains_admin(&locked_workspace, &locked_user.id, Some(role))?;
        rules::admin_change_is_safe(&locked_workspace.id, &locked_user.id, Some(&current_role), Some(role)).await?;

        if let Some(can_create_workspace) = can_create_workspace {
            if !locked_actor.is_some_and(is_instance_admin) {
                return Err(unauthorized());
            }
            update!(locked_user { can_create_workspace }).await?;
        }

        store::update_role(&locked_workspace.id, &locked_user.id, role).await
    })
    .await
}

pub async fn remove(workspace: &Workspace, user: &User, actor: Option<&User>) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
        let locked_workspace = rows::workspace(&workspace.id).await?;
        let locked_user = rows::find(&locked, Some(&user.id)).or_abort(404)?;
        let locked_actor = rows::find(&locked, actor_id(actor));
        let current_role = store::role(&locked_workspace.id, &user.id).await?.or_abort(404)?;

        authorizer::membership(locked_actor, &locked_workspace, None, Some(&current_role)).await?;
        assert_instance_admin_untouchable(locked_actor, locked_user)?;

        if locked_workspace.owner_id == user.id {
            return Err(InvalidInput::new()
                .with("member", "Transfer workspace ownership before removing its owner.")
                .into());
        }

        rules::admin_change_is_safe(&locked_workspace.id, &user.id, Some(&current_role), None).await?;
        assert_not_leaving_last_workspace(locked_actor, locked_user, &locked_workspace).await?;
        store::delete(&locked_workspace.id, &user.id).await
    })
    .await
}

/// Replaces every workspace membership of `user` with `memberships` (workspace id and role).
/// Only instance admins may do this.
pub async fn replace(user: &User, memberships: &[(String, String)], actor: Option<&User>) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let memberships = rules::memberships(memberships)?;
        let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
        authorizer::cross_workspace(rows::find(&locked, actor_id(actor))).await?;
        let current = current_memberships(&user.id).await?;

        let workspace_ids: Vec<String> = current.keys().chain(memberships.keys()).cloned().collect();
        let workspace_ids = rules::ids(&workspace_ids);
        let locked_workspaces = rows::workspaces(&as_options(&workspace_ids)).await?;
        if locked_workspaces.len() != workspace_ids.len() {
            laravel::abort!(404);
        }

        for (workspace_id, current_role) in &current {
            let locked_workspace = locked_workspaces
                .iter()
                .find(|workspace| &workspace.id == workspace_id)
                .or_abort(404)?;
            let next_role = memberships.get(workspace_id).copied();
            rules::owner_remains_admin(locked_workspace, &user.id, next_role)?;
            rules::admin_change_is_safe(workspace_id, &user.id, Some(current_role), next_role).await?;
        }

        for (workspace_id, role) in &memberships {
            if current.contains_key(workspace_id) {
                store::update_role(workspace_id, &user.id, role).await?;
            } else {
                store::insert(workspace_id, &user.id, role).await?;
            }
        }

        for workspace_id in current.keys().filter(|id| !memberships.contains_key(*id)) {
            store::delete(workspace_id, &user.id).await?;
        }

        Ok(())
    })
    .await
}

/// Detaches the user from every workspace and team before the account is deleted. Fails while
/// they still own a workspace or are its last administrator.
pub async fn prepare_user_deletion(user: &User, actor: Option<&User>) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        let locked = rows::users(&[actor_id(actor), Some(&user.id)]).await?;
        authorizer::cross_workspace(rows::find(&locked, actor_id(actor))).await?;
        let current = current_memberships(&user.id).await?;
        let owned_ids: Vec<String> = Workspace::query()
            .filter(Workspace::owner_id.eq(&user.id))
            .pluck(Workspace::id)
            .await?;
        let workspace_ids: Vec<String> = current.keys().chain(owned_ids.iter()).cloned().collect();
        rows::workspaces(&as_options(&rules::ids(&workspace_ids))).await?;

        if !owned_ids.is_empty() {
            return Err(InvalidInput::new()
                .with("user", "Transfer every owned workspace before deleting this user.")
                .into());
        }

        for (workspace_id, role) in &current {
            rules::admin_change_is_safe(workspace_id, &user.id, Some(role), None).await?;
        }

        db::table("team_user")
            .filter(col("user_id").eq(user.id.as_str()))
            .delete()
            .await?;
        db::table("user_workspace")
            .filter(col("user_id").eq(user.id.as_str()))
            .delete()
            .await?;

        Ok(())
    })
    .await
}

/// A user removing themself from their only workspace would be stranded on the "no workspace"
/// screen. Instance admins can always re-attach themselves.
async fn assert_not_leaving_last_workspace(
    actor: Option<&User>,
    target: &User,
    workspace: &Workspace,
) -> laravel::Result<()> {
    let Some(actor) = actor else {
        return Ok(());
    };
    if actor.id != target.id || is_instance_admin(target) {
        return Ok(());
    }

    let belongs_elsewhere = db::table("user_workspace")
        .filter(col("user_id").eq(target.id.as_str()))
        .filter(col("workspace_id").ne(workspace.id.as_str()))
        .exists()
        .await?;
    if !belongs_elsewhere {
        return Err(InvalidInput::new()
            .with("member", "You cannot remove yourself from your only workspace.")
            .into());
    }

    Ok(())
}

/// Only instance administrators may manage other instance administrators.
fn assert_instance_admin_untouchable(actor: Option<&User>, target: &User) -> laravel::Result<()> {
    if let Some(actor) = actor
        && is_instance_admin(target)
        && !is_instance_admin(actor)
    {
        return Err(laravel::abort_with(
            403,
            "Only an instance administrator can manage this member.",
        ));
    }

    Ok(())
}

async fn current_memberships(user_id: &str) -> laravel::Result<BTreeMap<String, String>> {
    #[derive(db::FromRow)]
    struct Membership {
        workspace_id: String,
        role: String,
    }

    let rows: Vec<Membership> = db::table("user_workspace")
        .select(["workspace_id", "role"])
        .filter(col("user_id").eq(user_id))
        .get()
        .await?;

    Ok(rows.into_iter().map(|row| (row.workspace_id, row.role)).collect())
}

fn actor_id(actor: Option<&User>) -> Option<&str> {
    actor.map(|actor| actor.id.as_str())
}

fn as_options(ids: &[String]) -> Vec<Option<&str>> {
    ids.iter().map(|id| Some(id.as_str())).collect()
}
