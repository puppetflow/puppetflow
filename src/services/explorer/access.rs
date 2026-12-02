use crate::proprietary::authorization::{AuthorizationContext, scope};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::services::feature_flags;

/// Every team of the workspace for administrators, the user's own teams otherwise.
pub async fn visible_team_ids(context: &AuthorizationContext, workspace_id: &str) -> laravel::Result<Vec<String>> {
    if scope::is_administrator(context) {
        return WorkspaceTeam::query()
            .filter(WorkspaceTeam::workspace_id.eq(workspace_id))
            .pluck(WorkspaceTeam::id)
            .await;
    }

    Ok(context.team_ids.clone())
}

pub async fn workspace_allowed(context: &AuthorizationContext) -> laravel::Result<bool> {
    Ok(scope::is_administrator(context)
        || (feature_flags::workspace_sharing_enabled().await? && context.is_workspace_member))
}

/// The visibilities that fall back to the personal space while their feature is disabled.
pub async fn owner_fallback_visibilities() -> laravel::Result<Vec<&'static str>> {
    let mut visibilities = vec!["owner"];
    if !feature_flags::workspace_sharing_enabled().await? {
        visibilities.push("workspace");
    }
    if !feature_flags::teams_enabled().await? {
        visibilities.push("team");
    }

    Ok(visibilities)
}
