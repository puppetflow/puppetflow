// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

//! The user a personal resource belongs to when an instance admin acts on behalf of another
//! workspace member, such as while browsing that member's personal space.

use laravel::db::{self, col};

use crate::models::User;
use crate::proprietary::authorization::is_instance_admin;

/// For mutations: only instance admins may act for someone else, and the target must be a member
/// of the workspace.
pub async fn resolve_owner_or_fail(
    actor: &User,
    workspace_id: &str,
    requested_owner_id: &str,
) -> laravel::Result<User> {
    if requested_owner_id == actor.id {
        return Ok(actor.clone());
    }

    if !is_instance_admin(actor) {
        return Err(laravel::abort(403));
    }

    workspace_member(workspace_id, requested_owner_id)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// For page rendering: falls back to the actor when the requested owner can't be impersonated.
pub async fn resolve_owner_or_fallback(
    actor: &User,
    workspace_id: &str,
    requested_owner_id: Option<&str>,
) -> laravel::Result<User> {
    let Some(requested_owner_id) = requested_owner_id else {
        return Ok(actor.clone());
    };
    if requested_owner_id == actor.id || !is_instance_admin(actor) {
        return Ok(actor.clone());
    }

    Ok(workspace_member(workspace_id, requested_owner_id)
        .await?
        .unwrap_or_else(|| actor.clone()))
}

async fn workspace_member(workspace_id: &str, user_id: &str) -> laravel::Result<Option<User>> {
    User::query()
        .filter(User::id.eq(user_id))
        .filter(db::exists(
            db::table("user_workspace")
                .filter(col("user_workspace.user_id").eq(col("users.id")))
                .filter(col("user_workspace.workspace_id").eq(workspace_id)),
        ))
        .first()
        .await
}
