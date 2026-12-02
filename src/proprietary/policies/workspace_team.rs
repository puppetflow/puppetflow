// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::auth::policy;

use crate::models::{User, Workspace};
use crate::proprietary::authorization::{AuthorizationContext, scope};
use crate::proprietary::models::WorkspaceTeam;

pub struct WorkspaceTeamPolicy;

#[policy]
impl WorkspaceTeamPolicy {
    pub async fn view_any(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;

        Ok(scope::can_enter_workspace(&context, &workspace.id))
    }

    pub async fn view(user: &User, team: &WorkspaceTeam) -> laravel::Result<bool> {
        let Some(workspace) = Workspace::find(&team.workspace_id).await? else {
            return Ok(false);
        };
        let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;

        Ok(scope::can_enter_workspace(&context, &workspace.id)
            && (scope::is_administrator(&context) || context.has_team(Some(&team.id))))
    }

    pub async fn create(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Self::can_administer(user, &workspace.id).await
    }

    pub async fn update(user: &User, team: &WorkspaceTeam) -> laravel::Result<bool> {
        match Workspace::find(&team.workspace_id).await? {
            Some(workspace) => Self::can_administer(user, &workspace.id).await,
            None => Ok(false),
        }
    }

    pub async fn delete(user: &User, team: &WorkspaceTeam) -> laravel::Result<bool> {
        Self::update(user, team).await
    }

    pub async fn manage_members(user: &User, team: &WorkspaceTeam) -> laravel::Result<bool> {
        let Some(workspace) = Workspace::find(&team.workspace_id).await? else {
            return Ok(false);
        };
        let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;

        Ok(scope::can_enter_workspace(&context, &workspace.id)
            && (scope::is_administrator(&context)
                || (context.workspace_sharing_enabled
                    && context.teams_enabled
                    && context.workspace_role.as_deref() == Some("manager")
                    && context.has_team(Some(&team.id)))))
    }
}

impl WorkspaceTeamPolicy {
    async fn can_administer(user: &User, workspace_id: &str) -> laravel::Result<bool> {
        let context = AuthorizationContext::for_workspace(user, workspace_id).await?;

        Ok(scope::can_enter_workspace(&context, workspace_id) && scope::is_administrator(&context))
    }
}
