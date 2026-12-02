// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::auth::policy;

use crate::models::{Folder, User, Workspace};
use crate::proprietary::authorization::{AuthorizationContext, scope};

pub struct FolderPolicy;

#[policy]
impl FolderPolicy {
    pub fn view_any(_user: &User) -> bool {
        true
    }

    pub async fn view(user: &User, folder: &Folder) -> laravel::Result<bool> {
        let context = AuthorizationContext::for_current_or(user, &folder.workspace_id).await?;

        Ok(scope::can_view(
            &context,
            &folder.workspace_id,
            folder.owner_id.as_deref(),
            Self::scope(folder),
            folder.team_id.as_deref(),
        ))
    }

    pub async fn create(user: &User, workspace: &Workspace) -> laravel::Result<bool> {
        let context = AuthorizationContext::for_workspace(user, &workspace.id).await?;

        Ok(scope::can_enter_workspace(&context, &workspace.id))
    }

    pub async fn update(user: &User, folder: &Folder) -> laravel::Result<bool> {
        let context = AuthorizationContext::for_current_or(user, &folder.workspace_id).await?;

        Ok(scope::can_manage(
            &context,
            &folder.workspace_id,
            folder.owner_id.as_deref(),
        ))
    }

    pub async fn delete(user: &User, folder: &Folder) -> laravel::Result<bool> {
        Self::update(user, folder).await
    }
}

impl FolderPolicy {
    fn scope(folder: &Folder) -> &'static str {
        match (folder.is_shared, &folder.team_id) {
            (false, _) => "owner",
            (true, None) => "workspace",
            (true, Some(_)) => "team",
        }
    }
}
