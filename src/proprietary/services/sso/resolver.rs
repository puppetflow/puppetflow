// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::models::{User, Workspace};
use crate::proprietary::models::{IdentityProvider, SsoRegistrationRequest, UserExternalIdentity};
use crate::services::auth::identity::{self, NewUser};
use crate::services::auth::registration_submission::{self, ORIGIN_SSO, Submission};
use crate::support::crypt::SafeEncrypted;
use crate::support::identity_email;

/// The account an external identity signs in as, provisioning it just in time when the provider
/// allows. `None` when the account awaits an administrator's approval.
pub async fn resolve(
    provider: &IdentityProvider,
    subject: &str,
    email: &str,
    name: &str,
) -> laravel::Result<Option<User>> {
    let email = identity_email::normalize(email);
    let subject_hash = subject_hash(subject);

    db::transaction_with_attempts(3, async |_| {
        let existing = UserExternalIdentity::query()
            .filter(UserExternalIdentity::identity_provider_id.eq(provider.id))
            .filter(UserExternalIdentity::external_subject_hash.eq(&subject_hash))
            .lock_for_update()
            .first()
            .await?;

        if let Some(mut existing) = existing {
            if !constant_time_eq(&existing.external_subject, subject) {
                laravel::abort!(409, "Identity subject collision.");
            }
            update!(existing {
                email_snapshot: Some(email.clone())
            })
            .await?;

            return User::find(existing.user_id.clone()).await?.or_abort(404).map(Some);
        }

        if !provider.jit_enabled {
            return Err(sso_error("This identity is not linked to a Puppetflow account."));
        }

        let email_taken = User::query()
            .filter(db::raw!("LOWER(email) = LOWER({email})"))
            .exists()
            .await?;
        if email_taken {
            return Err(sso_error(
                "An account already uses this email. Sign in locally and link this identity from your profile.",
            ));
        }

        if provider.config_string("provisioning_mode", "auto_join") == "approval" {
            request_approval(provider, subject, &subject_hash, &email, name).await?;
            return Ok(None);
        }

        let mut workspace_ids: Vec<String> = match provider.config.get("workspace_ids") {
            Some(Value::Array(ids)) => ids
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        };
        workspace_ids.dedup();
        let workspaces = Workspace::query()
            .filter(Workspace::id.is_in(workspace_ids))
            .get()
            .await?;
        if workspaces.is_empty() {
            return Err(sso_error("No workspace is configured for this identity provider."));
        }

        let user = identity::create_user(NewUser {
            name: &display_name(name, &email),
            email: &email,
            password: identity::random_password().await?,
            role: "member",
            timezone: None,
            can_create_workspace: Some(false),
        })
        .await?;

        create!(UserExternalIdentity {
            user_id: &user.id,
            identity_provider_id: provider.id,
            external_subject: subject,
            external_subject_hash: &subject_hash,
            email_snapshot: Some(email.clone()),
        })
        .await?;

        for workspace in &workspaces {
            if identity::membership_role(&workspace.id, &user.id).await?.is_some() {
                return Err(InvalidInput::new()
                    .with("user", "This user is already a member of this workspace.")
                    .into());
            }
            identity::insert_membership(&workspace.id, &user.id, "member").await?;
        }

        user.fresh().await
    })
    .await
}

/// Links the external identity to the user, whose email must match the identity's.
pub async fn link(user: &User, provider: &IdentityProvider, subject: &str, email: &str) -> laravel::Result<()> {
    let email = identity_email::normalize(email);
    if !constant_time_eq(&user.email, &email) {
        return Err(sso_error(
            "The external identity email must match your Puppetflow account email.",
        ));
    }

    let subject_hash = subject_hash(subject);
    let existing = UserExternalIdentity::query()
        .filter(UserExternalIdentity::identity_provider_id.eq(provider.id))
        .filter(UserExternalIdentity::external_subject_hash.eq(&subject_hash))
        .first()
        .await?;
    if existing.is_some_and(|existing| existing.user_id != user.id) {
        return Err(sso_error(
            "This external identity is already linked to another account.",
        ));
    }

    let current = UserExternalIdentity::query()
        .filter(UserExternalIdentity::user_id.eq(&user.id))
        .filter(UserExternalIdentity::identity_provider_id.eq(provider.id))
        .first()
        .await?;
    match current {
        Some(mut current) => {
            update!(current {
                external_subject: subject,
                external_subject_hash: &subject_hash,
                email_snapshot: Some(email.clone()),
            })
            .await?;
        }
        None => {
            create!(UserExternalIdentity {
                user_id: &user.id,
                identity_provider_id: provider.id,
                external_subject: subject,
                external_subject_hash: &subject_hash,
                email_snapshot: Some(email.clone()),
            })
            .await?;
        }
    }

    Ok(())
}

pub fn subject_hash(subject: &str) -> String {
    hex::encode(Sha256::digest(subject.as_bytes()))
}

async fn request_approval(
    provider: &IdentityProvider,
    subject: &str,
    subject_hash: &str,
    email: &str,
    name: &str,
) -> laravel::Result<()> {
    let name = display_name(name, email);
    let pending = SsoRegistrationRequest::query()
        .filter(SsoRegistrationRequest::identity_provider_id.eq(provider.id))
        .filter(SsoRegistrationRequest::external_subject_hash.eq(subject_hash))
        .first()
        .await?;

    if let Some(mut pending) = pending {
        let existing = crate::models::RegistrationRequest::find(pending.registration_request_id)
            .await?
            .or_abort(404)?;
        registration_submission::submit(Submission {
            name: &name,
            email,
            origin: ORIGIN_SSO,
            password: None,
            email_verified_at: Some(laravel::now().timestamp()),
            existing: Some(existing),
        })
        .await?;
        update!(pending {
            external_subject: SafeEncrypted::new(subject.to_owned())?
        })
        .await?;

        return Ok(());
    }

    let registration = registration_submission::submit(Submission {
        name: &name,
        email,
        origin: ORIGIN_SSO,
        password: None,
        email_verified_at: Some(laravel::now().timestamp()),
        existing: None,
    })
    .await?;

    let current = SsoRegistrationRequest::query()
        .filter(SsoRegistrationRequest::registration_request_id.eq(registration.id))
        .first()
        .await?;
    match current {
        Some(mut current) => {
            update!(current {
                identity_provider_id: provider.id,
                external_subject: SafeEncrypted::new(subject.to_owned())?,
                external_subject_hash: subject_hash,
                username: None,
            })
            .await?;
        }
        None => {
            create!(SsoRegistrationRequest {
                registration_request_id: registration.id,
                identity_provider_id: provider.id,
                external_subject: SafeEncrypted::new(subject.to_owned())?,
                external_subject_hash: subject_hash,
                username: None,
            })
            .await?;
        }
    }

    Ok(())
}

fn display_name(name: &str, email: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        email.split('@').next().unwrap_or_default().to_owned()
    } else {
        name.to_owned()
    }
}

fn sso_error(message: &str) -> laravel::Error {
    InvalidInput::new().with("sso", message).into()
}

fn constant_time_eq(expected: &str, actual: &str) -> bool {
    expected.len() == actual.len()
        && expected
            .bytes()
            .zip(actual.bytes())
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0
}
