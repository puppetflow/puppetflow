use laravel::prelude::*;

use crate::models::{User, Workspace};
use crate::proprietary::authorization::{AuthorizationContext, is_instance_admin};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::{WorkspacePolicy, WorkspaceTeamPolicy};

/// Workspace abilities that identity mutations check against the locked rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceAbility {
    Update,
    ManageMembers,
    TransferOwnership,
}

pub async fn workspace(actor: Option<&User>, ability: WorkspaceAbility, workspace: &Workspace) -> laravel::Result<()> {
    let Some(actor) = actor else {
        return Ok(());
    };

    AuthorizationContext::forget_all().await;
    match ability {
        WorkspaceAbility::Update => actor.authorize(WorkspacePolicy::update, workspace).await,
        WorkspaceAbility::ManageMembers => actor.authorize(WorkspacePolicy::manage_members, workspace).await,
        WorkspaceAbility::TransferOwnership => actor.authorize(WorkspacePolicy::transfer_ownership, workspace).await,
    }
}

pub async fn create(actor: Option<&User>) -> laravel::Result<()> {
    let Some(actor) = actor else {
        return Ok(());
    };

    AuthorizationContext::forget_all().await;
    actor.authorize(WorkspacePolicy::create, ()).await
}

pub async fn membership(
    actor: Option<&User>,
    workspace: &Workspace,
    next_role: Option<&str>,
    current_role: Option<&str>,
) -> laravel::Result<()> {
    self::workspace(actor, WorkspaceAbility::ManageMembers, workspace).await?;

    if actor.is_some() && (next_role == Some("admin") || current_role == Some("admin")) {
        self::workspace(actor, WorkspaceAbility::Update, workspace).await?;
    }

    Ok(())
}

/// Team managers may only provision plain members into their own teams; anything more needs
/// the workspace's update ability.
pub async fn team_membership(
    actor: Option<&User>,
    workspace: &Workspace,
    team: &WorkspaceTeam,
    next_role: Option<&str>,
    affected_roles: &[Option<String>],
    allow_member_provisioning: bool,
) -> laravel::Result<()> {
    let Some(actor) = actor else {
        return Ok(());
    };
    if team.workspace_id != workspace.id {
        return Err(unauthorized());
    }

    AuthorizationContext::forget_all().await;
    actor.authorize(WorkspaceTeamPolicy::manage_members, team).await?;

    if actor.can(WorkspacePolicy::update, workspace).await? {
        return Ok(());
    }

    let invalid_next_role = next_role.is_some_and(|role| !allow_member_provisioning || role != "member");
    let invalid_affected_role = affected_roles.iter().any(|role| match role.as_deref() {
        Some("member") => false,
        None => !allow_member_provisioning,
        Some(_) => true,
    });
    if invalid_next_role || invalid_affected_role {
        return Err(unauthorized());
    }

    Ok(())
}

pub async fn cross_workspace(actor: Option<&User>) -> laravel::Result<()> {
    let Some(actor) = actor else {
        return Ok(());
    };
    if !is_instance_admin(actor) {
        return Err(unauthorized());
    }

    AuthorizationContext::forget_all().await;

    Ok(())
}

pub fn unauthorized() -> laravel::Error {
    laravel::abort_with(403, "This action is unauthorized.")
}
