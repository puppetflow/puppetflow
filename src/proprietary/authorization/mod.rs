// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

pub mod assignment;
mod context;
pub mod on_behalf;
pub mod scope;
pub mod visibility;
mod workspace_access;
mod workspace_role;

pub use context::{AuthorizationContext, remember_session, share_session_with_policies};
pub use workspace_access::is_workspace_active;
pub use workspace_role::{effective_workspace_role, shared_workspace_role, workspace_role_of};

use crate::models::{User, Workspace};

pub fn is_instance_admin(user: &User) -> bool {
    user.role == "admin"
}

pub fn workspace_is_expired(workspace: &Workspace) -> bool {
    workspace
        .expires_at
        .is_some_and(|expires_at| expires_at < laravel::now().timestamp())
}
