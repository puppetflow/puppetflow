use laravel::auth::Auth;
use laravel::prelude::*;

use crate::models::User;
use crate::services::auth::{identity, session};

pub const EMAIL: &str = "safe-mode@puppetflow.local";
pub const NAME: &str = "Safe Mode Admin";
pub const WORKSPACE: &str = "Safe Mode Workspace";

/// In safe mode, signs the request in as the safe-mode administrator and opens its workspace.
/// Returns `None` outside safe mode.
pub async fn authenticate(auth: &Auth<User>, current: &Session) -> laravel::Result<Option<User>> {
    if !session::safe_mode() {
        return Ok(None);
    }

    let identity = identity::provision_safe_mode(EMAIL, NAME, WORKSPACE).await?;

    if auth.id().await?.as_deref() != Some(identity.user.id.as_str()) {
        session::log_in(auth, current, &identity.user, false).await?;
    }

    current.put(session::CURRENT_WORKSPACE, &identity.workspace.id);

    Ok(Some(identity.user))
}
