// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db::{self, col};

/// Whether the workspace exists and hasn't expired, memoized for the current request, job or
/// command because policies check it for every record of a list.
pub async fn is_workspace_active(workspace_id: &str) -> laravel::Result<bool> {
    laravel::once_for(workspace_id.to_owned(), |workspace_id| async move {
        db::table("workspaces")
            .filter(col("id").eq(workspace_id))
            .filter(col("expires_at").is_null() | col("expires_at").is_future())
            .exists()
            .await
    })
    .await
}
