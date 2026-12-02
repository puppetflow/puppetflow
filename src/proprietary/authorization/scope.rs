// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use crate::models::User;
use crate::proprietary::authorization::{AuthorizationContext, workspace_role_of};

pub fn can_view(
    context: &AuthorizationContext,
    workspace_id: &str,
    owner_id: Option<&str>,
    scope: &str,
    team_id: Option<&str>,
) -> bool {
    if !can_enter_workspace(context, workspace_id) {
        return false;
    }

    is_administrator(context)
        || owner_id == Some(context.user.id.as_str())
        || can_use(context, workspace_id, owner_id, scope, team_id)
}

pub fn can_manage(context: &AuthorizationContext, workspace_id: &str, owner_id: Option<&str>) -> bool {
    can_enter_workspace(context, workspace_id)
        && (is_administrator(context) || owner_id == Some(context.user.id.as_str()))
}

pub fn can_use(
    context: &AuthorizationContext,
    workspace_id: &str,
    owner_id: Option<&str>,
    scope: &str,
    team_id: Option<&str>,
) -> bool {
    if context.workspace_id != workspace_id {
        return false;
    }

    if context.is_instance_admin() {
        return true;
    }

    can_access_scope(context, owner_id, scope, team_id)
}

pub fn can_enter_workspace(context: &AuthorizationContext, workspace_id: &str) -> bool {
    context.workspace_id == workspace_id && (context.is_workspace_member || context.is_instance_admin())
}

pub fn is_administrator(context: &AuthorizationContext) -> bool {
    context.is_instance_admin()
        || (context.workspace_sharing_enabled && context.workspace_role.as_deref() == Some("admin"))
}

pub fn can_transfer_ownership(
    context: &AuthorizationContext,
    current_owner_id: &str,
    current_owner_role: Option<&str>,
) -> bool {
    if context.user.id == current_owner_id || context.is_instance_admin() {
        return true;
    }

    if !context.workspace_sharing_enabled {
        return false;
    }

    let requester_role = context.workspace_role.as_deref().unwrap_or("member");
    let owner_role = current_owner_role.unwrap_or("member");

    requester_role == "admin" || role_rank(requester_role) > role_rank(owner_role)
}

/// Fails with a `403` unless `user` may hand a resource owned by `current_owner_id` to someone else.
pub async fn authorize_ownership_change(
    user: &User,
    workspace_id: &str,
    current_owner_id: &str,
) -> laravel::Result<()> {
    let owner_role = workspace_role_of(workspace_id, current_owner_id).await?;
    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;

    if !can_transfer_ownership(&context, current_owner_id, owner_role.as_deref()) {
        return Err(laravel::abort_with(
            403,
            "You are not authorized to change the ownership of this resource.",
        ));
    }

    Ok(())
}

fn can_access_scope(
    context: &AuthorizationContext,
    owner_id: Option<&str>,
    scope: &str,
    team_id: Option<&str>,
) -> bool {
    match scope {
        "owner" | "user" => owner_id == Some(context.user.id.as_str()),
        "workspace" => context.workspace_sharing_enabled && context.is_workspace_member,
        "team" => context.teams_enabled && context.has_team(team_id),
        _ => false,
    }
}

fn role_rank(role: &str) -> u8 {
    match role {
        "manager" => 1,
        "admin" => 2,
        _ => 0,
    }
}
