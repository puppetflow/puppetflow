use laravel::config::Section;
use laravel::console::{Console, command};
use laravel::db::{self, col};
use laravel::prelude::*;

use crate::config::app::AppSettings;
use crate::models::{User, Workspace};
use crate::services::admin::user_deletion;
use crate::services::auth::{identity, safe_mode};
use crate::services::workspace::{cascade, membership, provisioner, rows};

/// Remove the temporary Safe Mode identity when Safe Mode is disabled
#[command("safe-mode:cleanup")]
pub async fn cleanup(app: Section<AppSettings>, console: &mut Console) -> laravel::Result<()> {
    if app.safe_mode {
        console.info("Safe Mode is enabled; keeping its temporary identity.");

        return Ok(());
    }

    delete_safe_mode_user().await?;
    console.info("Safe Mode identity cleanup completed.");

    Ok(())
}

/// Deletes the Safe Mode administrator, handing each workspace they own to another member, or
/// deleting it when they are its only member.
async fn delete_safe_mode_user() -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        identity::lock(&[&format!("email:{}", safe_mode::EMAIL), "first-admin", "safe-mode"]).await?;
        let Some(user) = User::query().filter(User::email.eq(safe_mode::EMAIL)).first().await? else {
            return Ok(());
        };

        let owned_ids: Vec<String> = Workspace::query()
            .filter(Workspace::owner_id.eq(&user.id))
            .order_by(Workspace::id.asc())
            .pluck(Workspace::id)
            .await?;
        let successor_ids: Vec<String> = db::table("users")
            .join("user_workspace", col("user_workspace.user_id").eq(col("users.id")))
            .filter(col("user_workspace.workspace_id").is_in(&owned_ids))
            .filter(col("users.id").ne(user.id.as_str()))
            .pluck("users.id")
            .await?;
        let user_ids: Vec<Option<&str>> = std::iter::once(user.id.as_str())
            .chain(successor_ids.iter().map(String::as_str))
            .map(Some)
            .collect();
        rows::users(&user_ids).await?;
        let workspace_ids: Vec<Option<&str>> = owned_ids.iter().map(|id| Some(id.as_str())).collect();
        let locked_workspaces = rows::workspaces(&workspace_ids).await?;

        for workspace_id in &owned_ids {
            let Some(workspace) = locked_workspaces.iter().find(|workspace| &workspace.id == workspace_id) else {
                continue;
            };
            if workspace.owner_id != user.id {
                continue;
            }

            let successor_id: Option<String> = db::table("users")
                .join("user_workspace", col("user_workspace.user_id").eq(col("users.id")))
                .filter(col("user_workspace.workspace_id").eq(workspace.id.as_str()))
                .filter(col("users.id").ne(user.id.as_str()))
                .order_by(db::raw!("CASE WHEN user_workspace.role = 'admin' THEN 0 ELSE 1 END"))
                .order_by("users.id")
                .value("users.id")
                .await?;
            match successor_id {
                Some(successor_id) => {
                    let successor = User::find(&successor_id).await?.or_abort(404)?;
                    provisioner::transfer_ownership(workspace, &successor, None).await?;
                }
                None => cascade::delete_workspace(workspace.clone()).await?,
            }
        }

        membership::prepare_user_deletion(&user, None).await?;
        user_deletion::delete(user).await
    })
    .await
}
