use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::models::{User, WorkspaceInvitation};
use crate::proprietary::authorization::is_instance_admin;
use crate::services::auth::identity;
use crate::services::workspace::authorizer::unauthorized;
use crate::services::workspace::rows;
use crate::support::identity_email;

enum Attempt {
    Changed(User),
    Retry { nested: bool },
}

/// Changes the user's email, clearing its verification when it differs and dropping pending
/// invitations for either address in the user's workspaces. Only the user or an instance admin
/// may change it.
pub async fn change_email(user: &User, email: &str, actor: Option<&User>) -> laravel::Result<User> {
    let email = identity_email::normalize(email);

    for attempt in 1..=3 {
        let fresh = User::find(user.id.clone()).await?.or_abort(404)?;
        let expected = identity_email::normalize(&fresh.email);

        let result = db::transaction_with_attempts(3, async |tx| {
            identity::lock(&[&format!("email:{expected}"), &format!("email:{email}")]).await?;
            let locked = rows::users(&[actor.map(|actor| actor.id.as_str()), Some(&user.id)]).await?;
            let mut locked_user = rows::find(&locked, Some(&user.id)).cloned().or_abort(404)?;
            let locked_actor = rows::find(&locked, actor.map(|actor| actor.id.as_str()));
            let previous = identity_email::normalize(&locked_user.email);

            if previous != expected {
                return Ok(Attempt::Retry { nested: tx.level() > 1 });
            }
            if let Some(locked_actor) = locked_actor
                && locked_actor.id != locked_user.id
                && !is_instance_admin(locked_actor)
            {
                return Err(unauthorized());
            }

            let email_verified_at = if previous == email {
                locked_user.email_verified_at
            } else {
                None
            };
            update!(locked_user {
                email: email.clone(),
                email_verified_at,
            })
            .await?;

            if previous != email {
                let user_id = locked_user.id.as_str();
                WorkspaceInvitation::query()
                    .filter(db::raw!(
                        "workspace_id IN (SELECT workspace_id FROM user_workspace WHERE user_id = {user_id})"
                    ))
                    .filter(db::raw!(
                        "(LOWER(email) = LOWER({previous}) OR LOWER(email) = LOWER({email}))"
                    ))
                    .delete()
                    .await?;
            }

            Ok(Attempt::Changed(locked_user.fresh().await?.or_abort(404)?))
        })
        .await;

        match result {
            Ok(Attempt::Changed(user)) => return Ok(user),
            Ok(Attempt::Retry { nested: false }) if attempt < 3 => continue,
            Ok(Attempt::Retry { .. }) => {
                return Err(InvalidInput::new()
                    .with("email", "The account email changed concurrently. Retry the operation.")
                    .into());
            }
            Err(error) if db::is_unique_violation(&error) && error.to_string().contains("users_email") => {
                return Err(InvalidInput::new()
                    .with("email", "The email has already been taken.")
                    .into());
            }
            Err(error) => return Err(error),
        }
    }

    unreachable!("the last attempt always returns")
}
