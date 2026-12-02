// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::auth::policy;

use crate::models::{User, Workspace};
use crate::proprietary::authorization::{AuthorizationContext, is_instance_admin, scope, workspace_is_expired};

pub struct WorkspacePolicy;

#[policy]
impl WorkspacePolicy {
    pub fn view_any(_user: &User) -> bool {
        true
    }

    pub async fn view(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        if !Self::can_access(user, workspace) {
            return Ok(false);
        }

        let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;

        Ok(scope::can_enter_workspace(&context, &workspace.id))
    }

    pub fn create(user: &User) -> bool {
        is_instance_admin(user) || user.can_create_workspace
    }

    pub async fn update(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Self::can_administer(user, workspace).await
    }

    pub async fn delete(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        Self::can_administer(user, workspace).await
    }

    pub fn transfer_ownership(user: &User, workspace: &Workspace) -> bool {
        is_instance_admin(user) || (!workspace_is_expired(workspace) && workspace.owner_id == user.id)
    }

    pub async fn manage_members(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        if !Self::can_access(user, workspace) {
            return Ok(false);
        }

        let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;

        Ok(scope::can_enter_workspace(&context, &workspace.id) && scope::is_administrator(&context))
    }
}

impl WorkspacePolicy {
    async fn can_administer(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        if !Self::can_access(user, workspace) {
            return Ok(false);
        }

        let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;

        Ok(scope::can_enter_workspace(&context, &workspace.id)
            && (context.is_instance_admin()
                || (context.workspace_sharing_enabled && context.workspace_role.as_deref() == Some("admin"))))
    }

    fn can_access(user: &User, workspace: &Workspace) -> bool {
        is_instance_admin(user) || !workspace_is_expired(workspace)
    }
}
