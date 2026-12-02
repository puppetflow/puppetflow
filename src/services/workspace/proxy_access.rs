use laravel::validation::InvalidInput;

use crate::models::{User, WorkspaceProxy};
use crate::proprietary::authorization::AuthorizationContext;
use crate::proprietary::authorization::visibility::{SharedColumns, shared_use};

/// The proxy, when it exists in the workspace and `user` may use it. Otherwise a validation error
/// on `error_key` (`workspace_proxy_id` by default for callers).
pub async fn ensure_usable(
    proxy_id: Option<i64>,
    workspace_id: &str,
    user: &User,
    error_key: &str,
) -> laravel::Result<WorkspaceProxy> {
    let Some(proxy_id) = proxy_id else {
        return Err(InvalidInput::new().with(error_key, "Select a proxy.").into());
    };

    let context = AuthorizationContext::for_workspace(user, workspace_id).await?;
    WorkspaceProxy::query()
        .filter(WorkspaceProxy::id.eq(proxy_id))
        .filter(WorkspaceProxy::workspace_id.eq(workspace_id))
        .filter(usable(&context))
        .first()
        .await?
        .ok_or_else(|| {
            InvalidInput::new()
                .with(error_key, "The selected proxy is not available to the trigger owner.")
                .into()
        })
}

pub fn usable(context: &AuthorizationContext) -> laravel::db::Condition {
    shared_use(
        context,
        &SharedColumns::of("workspace_proxies")
            .scope("visibility")
            .always_visible("managed_by_env"),
    )
}
