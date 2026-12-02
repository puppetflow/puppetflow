// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::auth::{Access, policy};
use laravel::db::{self, col};

use crate::models::{Flow, User};
use crate::proprietary::authorization::{
    AuthorizationContext, is_instance_admin, is_workspace_active, scope, workspace_role_of,
};

pub struct FlowPolicy;

#[policy]
impl FlowPolicy {
    pub fn view_any(_user: &User) -> bool {
        true
    }

    pub async fn view(user: &User, flow: &Flow) -> laravel::Result<bool> {
        if !Self::can_access_workspace(user, flow).await? {
            return Ok(false);
        }

        let context = AuthorizationContext::for_current_or(user, &flow.workspace_id).await?;

        Ok(Self::can_view(&context, flow))
    }

    pub fn create(_user: &User) -> bool {
        true
    }

    pub async fn update(user: &User, flow: &Flow) -> laravel::Result<bool> {
        Self::can_manage(user, flow).await
    }

    pub async fn delete(user: &User, flow: &Flow) -> laravel::Result<bool> {
        Self::can_manage(user, flow).await
    }

    pub async fn manage_scope(user: &User, flow: &Flow) -> laravel::Result<bool> {
        Self::can_manage(user, flow).await
    }

    pub async fn transfer_ownership(user: &User, flow: &Flow) -> laravel::Result<bool> {
        if !Self::can_access_workspace(user, flow).await? {
            return Ok(false);
        }

        let context = AuthorizationContext::for_current_or(user, &flow.workspace_id).await?;
        let owner_role = workspace_role_of(&flow.workspace_id, &flow.owner_id).await?;

        Ok(scope::can_enter_workspace(&context, &flow.workspace_id)
            && scope::can_transfer_ownership(&context, &flow.owner_id, owner_role.as_deref()))
    }

    pub async fn execute(user: &User, flow: &Flow) -> laravel::Result<bool> {
        if !Self::can_access_workspace(user, flow).await? {
            return Ok(false);
        }

        let context = AuthorizationContext::for_workspace(user, &flow.workspace_id).await?;

        Ok(Self::can_view(&context, flow))
    }

    pub async fn execute_automated(user: &User, flow: &Flow) -> laravel::Result<Access> {
        if !Self::execute(user, flow).await? {
            return Ok(Access::from(false));
        }

        if !flow.is_published {
            // `Access` can't carry a 422 together with its message.
            return Err(laravel::abort_with(
                422,
                "This flow is unpublished and cannot be run automatically.",
            ));
        }

        Ok(Access::allow())
    }

    pub async fn view_runs(user: &User, flow: &Flow) -> laravel::Result<bool> {
        if Self::run_access_follows_visibility(flow).await? {
            return Self::view(user, flow).await;
        }

        Self::can_manage(user, flow).await
    }
}

impl FlowPolicy {
    async fn can_manage(user: &User, flow: &Flow) -> laravel::Result<bool> {
        if !Self::can_access_workspace(user, flow).await? {
            return Ok(false);
        }

        let context = AuthorizationContext::for_current_or(user, &flow.workspace_id).await?;

        Ok(scope::can_manage(&context, &flow.workspace_id, Some(&flow.owner_id)))
    }

    fn can_view(context: &AuthorizationContext, flow: &Flow) -> bool {
        scope::can_view(
            context,
            &flow.workspace_id,
            Some(&flow.owner_id),
            &flow.visibility,
            flow.team_id.as_deref(),
        )
    }

    async fn can_access_workspace(user: &User, flow: &Flow) -> laravel::Result<bool> {
        Ok(is_instance_admin(user) || is_workspace_active(&flow.workspace_id).await?)
    }

    async fn run_access_follows_visibility(flow: &Flow) -> laravel::Result<bool> {
        if let Some(workspace) = flow.workspace.try_loaded() {
            return Ok(workspace.flow_run_access_follows_visibility);
        }

        Ok(db::table("workspaces")
            .filter(col("id").eq(flow.workspace_id.as_str()))
            .value::<bool>("flow_run_access_follows_visibility")
            .await?
            .unwrap_or(false))
    }
}
