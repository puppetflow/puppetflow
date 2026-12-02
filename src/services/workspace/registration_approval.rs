use laravel::db;
use laravel::hash::PasswordHash;
use laravel::model::update;
use laravel::prelude::*;

use crate::models::{RegistrationRequest, User, Workspace};
use crate::proprietary::services::workspace::sso_registration;
use crate::services::auth::identity;
use crate::services::workspace::membership;

/// Creates the requested account and adds it to `workspace_memberships` (workspace id and role).
/// `cross_workspace` replaces every membership at once, which only instance admins may do.
pub async fn approve(
    registration: &RegistrationRequest,
    workspace_memberships: &[(String, String)],
    actor: &User,
    cross_workspace: bool,
) -> laravel::Result<User> {
    db::transaction_with_attempts(3, async |_| {
        let pending = RegistrationRequest::query()
            .filter(RegistrationRequest::id.eq(registration.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?;
        let email = pending.email.as_str();
        if User::query()
            .filter(db::raw!("LOWER(email) = LOWER({email})"))
            .exists()
            .await?
        {
            return Err(laravel::abort_with(409, "An account already exists for this email."));
        }

        let password = match &pending.password {
            Some(hash) => PasswordHash::from(hash.as_str()),
            None => identity::random_password().await?,
        };
        let mut user = identity::create_user(identity::NewUser {
            name: &pending.name,
            email: &pending.email,
            password,
            role: "member",
            timezone: None,
            can_create_workspace: Some(false),
        })
        .await?;
        if let Some(verified_at) = pending.email_verified_at {
            update!(user {
                email_verified_at: Some(verified_at)
            })
            .await?;
        }

        sso_registration::link_approved(&pending, &user).await?;

        if cross_workspace {
            membership::replace(&user, workspace_memberships, Some(actor)).await?;
        } else {
            for (workspace_id, role) in workspace_memberships {
                let workspace = Workspace::find(workspace_id.clone()).await?.or_abort(404)?;
                membership::attach(&workspace, &user, role, Some(actor)).await?;
            }
        }

        pending.delete().await?;

        user.fresh().await?.or_abort(404)
    })
    .await
}

pub async fn reject(registration: &RegistrationRequest) -> laravel::Result<()> {
    db::transaction_with_attempts(3, async |_| {
        RegistrationRequest::query()
            .filter(RegistrationRequest::id.eq(registration.id))
            .lock_for_update()
            .first()
            .await?
            .or_abort(404)?
            .delete()
            .await?;

        Ok(())
    })
    .await
}
