// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db::{self, col};

use crate::models::User;
use crate::proprietary::authorization::{AuthorizationContext, is_instance_admin};
use crate::proprietary::services::feature_flags;

/// The user's pivot role in the workspace, or `None` when they aren't a member.
pub async fn workspace_role_of(workspace_id: &str, user_id: &str) -> laravel::Result<Option<String>> {
    db::table("user_workspace")
        .filter(col("workspace_id").eq(workspace_id))
        .filter(col("user_id").eq(user_id))
        .value("role")
        .await
}

/// The role the frontend sees in the current workspace. Pivot roles grant nothing while sharing
/// roles are disabled, so they degrade to `member`.
pub async fn effective_workspace_role(
    user: &User,
    current_workspace_id: Option<&str>,
) -> laravel::Result<Option<String>> {
    let Some(workspace_id) = current_workspace_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };

    let cached = AuthorizationContext::cached_for(user, workspace_id)
        .await
        .and_then(|context| context.workspace_role.clone());
    let role = match cached {
        Some(role) => Some(role),
        None => workspace_role_of(workspace_id, &user.id).await?,
    };
    let Some(role) = role else {
        return Ok(None);
    };

    if role != "member" && !feature_flags::sharing_roles_enabled().await? {
        return Ok(Some("member".to_owned()));
    }

    Ok(Some(role))
}

/// The `auth.user.workspace_role` shared with every page.
pub async fn shared_workspace_role(user: &User, current_workspace_id: Option<&str>) -> laravel::Result<String> {
    Ok(match effective_workspace_role(user, current_workspace_id).await? {
        Some(role) => role,
        None if is_instance_admin(user) => "admin".to_owned(),
        None => "member".to_owned(),
    })
}
