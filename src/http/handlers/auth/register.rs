use laravel::auth::Auth;
use laravel::db;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

use super::{inertia_visit, remember_intended};
use crate::config::app::AppSettings;
use crate::http::FlashMessage;
use crate::models::{RegistrationRequest, Setting, User, Workspace, WorkspaceInvitation};
use crate::services::auth::identity::{self, NewUser};
use crate::services::auth::registration_submission::{self, ORIGIN_PASSWORD, Submission};
use crate::services::auth::session;
use crate::support::identity_email;

#[laravel::query]
pub struct RegisterQuery {
    redirect: Option<String>,
    invitation: Option<String>,
    submitted: Option<String>,
}

#[laravel::input]
pub struct InvitationToken {
    invitation_token: Option<String>,
}

#[laravel::input]
#[validate(anyone)]
pub struct RegisterForm {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, email, max_length(255), unique(User::email))]
    email: String,
    #[validate(required, password, confirmed)]
    password: Password,
    #[validate(timezone)]
    timezone: Option<String>,
}

pub async fn show(current: Session, Query(query): Query<RegisterQuery>) -> laravel::Result<Page> {
    remember_intended(&current, query.redirect.as_deref());
    let submitted = is_truthy(query.submitted.as_deref());

    let invitation = match &query.invitation {
        Some(token) => valid_invitation(token).await?,
        None => None,
    };

    if invitation.is_none()
        && !submitted
        && User::query().exists().await?
        && !Setting::invitation_requests_enabled().await?
    {
        laravel::abort!(403, "Invitation requests are disabled.");
    }

    let invitation_props = match &invitation {
        Some(invitation) => {
            let workspace_name: Option<String> = Workspace::query()
                .filter(Workspace::id.eq(&invitation.workspace_id))
                .value(Workspace::name)
                .await?;
            json!({
                "token": invitation.token,
                "email": invitation.email,
                "workspace": workspace_name,
                "registrationSubmitted": invitation.registration_submitted_at.is_some(),
            })
        }
        None => Value::Null,
    };

    Ok(inertia::render(
        "Auth/Register/Register",
        props! {
            firstUserSetup => invitation.is_none() && !User::query().exists().await?,
            defaultTimezone => laravel::config().section::<AppSettings>().default_timezone.clone(),
            registrationSubmitted => submitted,
            invitation => invitation_props,
        },
    ))
}

pub async fn store(auth: Auth<User>, current: Session, request: Request) -> laravel::Result<Response> {
    if Setting::magic_link_enabled().await? {
        laravel::abort!(404);
    }

    let token: InvitationToken = request.parse()?;
    let invitation = match token.invitation_token.as_deref().filter(|token| !token.is_empty()) {
        Some(token) => match valid_invitation(token).await? {
            Some(invitation) => Some(invitation),
            None => {
                return Err(InvalidInput::new()
                    .with("invitation_token", "This invitation is no longer valid.")
                    .into());
            }
        },
        None => None,
    };

    if invitation.is_none() && User::query().exists().await? && !Setting::invitation_requests_enabled().await? {
        laravel::abort!(403, "Invitation requests are disabled.");
    }

    let form: RegisterForm = request.validate().await?;

    if let Some(invitation) = &invitation
        && identity_email::normalize(&invitation.email) != identity_email::normalize(&form.email)
    {
        return Err(InvalidInput::new()
            .with("email", "This invitation was issued for a different email address.")
            .into());
    }

    let email = identity_email::normalize(&form.email);

    if let Some(invitation) = &invitation {
        let submitted =
            identity::submit_invitation_registration(invitation, &form.name, Some(form.password.as_str()), false)
                .await?;
        identity::provision_invited_user(&submitted).await?;

        return Ok(Redirect::to(session::login_url())
            .with_success("Your account has been created. You can now sign in.")
            .into_response());
    }

    if User::query().exists().await? {
        let password = laravel::hash::make(&form.password).await?;
        registration_submission::submit(Submission {
            name: &form.name,
            email: &email,
            origin: ORIGIN_PASSWORD,
            password: Some(password.as_str().to_owned()),
            email_verified_at: None,
            existing: None::<RegistrationRequest>,
        })
        .await?;

        return Ok(Redirect::to(session::register_url())
            .with_query([("submitted", "1")])
            .into_response());
    }

    let created = db::transaction_with_attempts(3, async |_| {
        let role = identity::role_for_self_registration(Some(&email)).await?;
        if User::query().exists().await? {
            laravel::abort!(403, "A valid workspace invitation is required.");
        }
        if User::query()
            .filter(db::raw!("LOWER(email) = LOWER({email})"))
            .exists()
            .await?
        {
            return Err(email_taken());
        }

        let user = identity::create_user(NewUser {
            name: &form.name,
            email: &email,
            password: laravel::hash::make(&form.password).await?,
            role,
            timezone: form.timezone.as_deref(),
            can_create_workspace: None,
        })
        .await?;
        let workspace =
            identity::ensure_owned_workspace(&user, &format!("{}'s Workspace", user.name), None, Some(&user), true)
                .await?;

        Ok((user, workspace))
    })
    .await;
    let (user, workspace) = match created {
        Ok(created) => created,
        Err(error) if error.to_string().contains("users_email") => return Err(email_taken()),
        Err(error) => return Err(error),
    };

    session::log_in(&auth, &current, &user, false).await?;
    current.put(session::CURRENT_WORKSPACE, &workspace.id);
    identity::remember_workspace(&user, Some(&workspace)).await?;

    session::redirect_to(inertia_visit(&request), &session::pull_intended(&current))
}

async fn valid_invitation(token: &str) -> laravel::Result<Option<WorkspaceInvitation>> {
    WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::token.eq(token))
        .filter(WorkspaceInvitation::expires_at.gt(laravel::now().timestamp()))
        .first()
        .await
}

fn email_taken() -> laravel::Error {
    InvalidInput::new()
        .with("email", "The email has already been taken.")
        .into()
}

/// Whether a query flag is on, as `1`, `true`, `on` or `yes`.
pub(crate) fn is_truthy(value: Option<&str>) -> bool {
    value.is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}
