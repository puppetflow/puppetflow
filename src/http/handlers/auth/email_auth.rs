use laravel::auth::Auth;
use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{InvalidInput, ValidRequest};
use serde_json::{Map, Value, json};

use crate::models::{EmailAuthChallenge, Setting, User, Workspace, WorkspaceInvitation};
use crate::services::auth::identity::{self, NewUser};
use crate::services::auth::registration_submission::{self, ORIGIN_EMAIL, Submission};
use crate::services::auth::{challenges, session};
use crate::support::{identity_email, json, str};

#[laravel::input]
#[validate(anyone)]
pub struct RequestCode {
    #[validate(required, email, max_length(255))]
    email: String,
    #[validate(required, one_of("login", "register"))]
    intent: String,
    #[validate(max_length(255), required_if(intent, "register").message("The :attribute field is required."))]
    name: Option<String>,
    #[validate(timezone)]
    timezone: Option<String>,
    #[validate(max_length(255))]
    invitation_token: Option<String>,
    remember: Option<bool>,
}

#[laravel::input]
#[validate(anyone)]
pub struct VerifyCode {
    #[validate(required, uuid)]
    challenge_id: String,
    #[validate(required, digits(6))]
    code: String,
}

pub async fn request_code(current: Session, form: ValidRequest<RequestCode>) -> laravel::Result<Json<Value>> {
    if !Setting::magic_link_enabled().await? {
        laravel::abort!(404);
    }

    let email = identity_email::normalize(&form.email);
    let invitation = invitation(form.invitation_token.as_deref()).await?;

    if let Some(invitation) = &invitation
        && invitation.email.to_lowercase() != email
    {
        return Err(email_error("Use the email address that received this invitation."));
    }

    if form.intent == "register"
        && invitation.is_none()
        && User::query().exists().await?
        && !Setting::invitation_requests_enabled().await?
    {
        return Err(email_error("Invitation requests are disabled."));
    }

    let intended = current
        .get::<String>(session::INTENDED)
        .filter(|path| session::is_internal_path(path));
    let remember = form.intent == "login" || form.remember.unwrap_or(false);

    let mut context = Map::new();
    if let Some(name) = form.name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        context.insert("name".into(), name.into());
    }
    if let Some(timezone) = form.timezone.as_deref().filter(|timezone| !timezone.is_empty()) {
        context.insert("timezone".into(), timezone.into());
    }
    if let Some(invitation) = &invitation {
        context.insert("invitation_token".into(), invitation.token.clone().into());
    }
    if let Some(intended) = intended {
        context.insert("redirect_path".into(), intended.into());
    }
    if remember {
        context.insert("remember".into(), true.into());
    }

    let ip = form.request().ip().to_string();
    let challenge = challenges::issue(&email, &form.intent, context, Some(&ip)).await?;

    Ok(Json(json!({
        "challenge_id": challenge.id,
        "email": challenge.email,
        "expires_at": json::format(&challenge.expires_at),
        "resend_after_seconds": challenges::resend_after_seconds(),
    })))
}

pub async fn verify(
    auth: Auth<User>,
    current: Session,
    Valid(form): Valid<VerifyCode>,
) -> laravel::Result<Json<Value>> {
    if !Setting::magic_link_enabled().await? {
        laravel::abort!(404);
    }

    let id: Uuid = form.challenge_id.parse().ok().or_abort(404)?;
    let challenge = EmailAuthChallenge::find_or_fail(id).await?;
    let challenge = challenges::consume_pin(&challenge, &form.code).await?;

    Ok(Json(json!({
        "redirect": complete(&auth, &current, &challenge).await?,
    })))
}

pub async fn magic(
    auth: Auth<User>,
    current: Session,
    Params((challenge, token)): Params<(Uuid, String)>,
) -> laravel::Result<Redirect> {
    let challenge = EmailAuthChallenge::find_or_fail(challenge).await?;
    if !Setting::magic_link_enabled().await? {
        return Ok(Redirect::to(session::login_url())
            .with_errors(InvalidInput::new().with("email", "Email sign-in is currently disabled.")));
    }

    let completed = async {
        let challenge = challenges::consume_token(&challenge, &token).await?;
        complete(&auth, &current, &challenge).await
    }
    .await;

    match completed {
        Ok(url) => Ok(Redirect::to(url)),
        Err(error) => match error.downcast_ref::<InvalidInput>() {
            Some(errors) => Ok(Redirect::to(session::login_url()).with_errors(errors.clone())),
            None => Err(error),
        },
    }
}

/// Signs the verified address in, registering it first when the challenge allows, and returns
/// where to go next.
async fn complete(auth: &Auth<User>, current: &Session, challenge: &EmailAuthChallenge) -> laravel::Result<String> {
    let context = match challenge.context.as_ref() {
        Some(Value::Object(context)) => context.clone(),
        _ => Map::new(),
    };
    let invitation_token = context.get("invitation_token").and_then(Value::as_str);
    let invitation = invitation(invitation_token).await?;

    if context.get("invitation_token").is_some_and(is_filled) && invitation.is_none() {
        return Err(email_error(
            "This workspace invitation has expired or is no longer available.",
        ));
    }

    if challenge.intent == "register" && invitation.is_none() && User::query().exists().await? {
        if !Setting::invitation_requests_enabled().await? {
            return Err(email_error("Invitation requests are disabled."));
        }

        registration_submission::submit(Submission {
            name: context.get("name").and_then(Value::as_str).unwrap_or_default(),
            email: &challenge.email,
            origin: ORIGIN_EMAIL,
            password: None,
            email_verified_at: Some(laravel::now().timestamp()),
            existing: None,
        })
        .await?;

        return Ok("/register?submitted=1".to_owned());
    }

    let resolved = db::transaction_with_attempts(3, async |_| {
        identity::role_for_self_registration(Some(&challenge.email)).await?;
        let email = challenge.email.as_str();
        let existing = User::query()
            .filter(db::raw!("LOWER(email) = LOWER({email})"))
            .first()
            .await?;

        let user = match existing {
            None if challenge.intent == "login" => {
                return Err(email_error("No account exists for this email."));
            }
            None => {
                if invitation.is_none() && User::query().exists().await? {
                    return Err(email_error("A valid workspace invitation is required."));
                }
                create_user(challenge, &context).await?
            }
            Some(mut user) => {
                if user.email_verified_at.is_none() {
                    update!(user {
                        email_verified_at: Some(laravel::now().timestamp())
                    })
                    .await?;
                }
                user
            }
        };

        let workspace = resolve_workspace(&user, challenge, invitation.as_ref(), &context).await?;

        Ok((user, workspace))
    })
    .await;
    let (user, workspace) = match resolved {
        Ok(resolved) => resolved,
        Err(error) if error.to_string().contains("users_email") => {
            return Err(email_error("An account already exists for this email address."));
        }
        Err(error) => return Err(error),
    };

    let redirect = context
        .get("redirect_path")
        .and_then(Value::as_str)
        .filter(|path| session::is_internal_path(path))
        .unwrap_or("/")
        .to_owned();
    let remember = context.get("remember") == Some(&Value::Bool(true));
    current.put(session::INTENDED, &redirect);

    if !session::safe_mode() && identity::has_two_factor_enabled(&user) {
        session::start_two_factor_challenge(
            current,
            &user,
            remember,
            workspace.as_ref().map(|workspace| workspace.id.as_str()),
        );

        return Ok(session::two_factor_challenge_url());
    }

    session::log_in(auth, current, &user, remember).await?;
    match &workspace {
        Some(workspace) => current.put(session::CURRENT_WORKSPACE, &workspace.id),
        None => current.forget(session::CURRENT_WORKSPACE),
    }
    identity::remember_workspace(&user, workspace.as_ref()).await?;

    Ok(current
        .pull::<String>(session::INTENDED)
        .unwrap_or_else(|| "/".to_owned()))
}

async fn create_user(challenge: &EmailAuthChallenge, context: &Map<String, Value>) -> laravel::Result<User> {
    let email_name = title_case(
        &challenge
            .email
            .split('@')
            .next()
            .unwrap_or_default()
            .replace(['.', '_', '-'], " "),
    );
    let name = context
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or(email_name, str::to_owned);
    let role = identity::role_for_self_registration(None).await?;

    let mut user = identity::create_user(NewUser {
        name: &name,
        email: &challenge.email,
        password: identity::random_password().await?,
        role,
        timezone: context.get("timezone").and_then(Value::as_str),
        can_create_workspace: None,
    })
    .await?;
    update!(user {
        email_verified_at: Some(laravel::now().timestamp())
    })
    .await?;

    Ok(user)
}

async fn resolve_workspace(
    user: &User,
    challenge: &EmailAuthChallenge,
    invitation: Option<&WorkspaceInvitation>,
    context: &Map<String, Value>,
) -> laravel::Result<Option<Workspace>> {
    if let Some(invitation) = invitation {
        if invitation.email.to_lowercase() != challenge.email {
            return Err(email_error("This invitation does not match the verified email."));
        }

        return identity::consume_invitation(invitation, user).await.map(Some);
    }

    if let Some(workspace_id) = context
        .get("workspace_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        return match identity::accessible_workspace(user, workspace_id).await? {
            Some(workspace) => Ok(Some(workspace)),
            None => Err(email_error("The requested workspace is no longer available.")),
        };
    }

    if let Some(existing) = identity::preferred_workspace(user).await? {
        return Ok(Some(existing));
    }

    if !identity::is_admin(user) && !user.can_create_workspace {
        return Ok(None);
    }

    let name = format!("{}'s Workspace", user.name);
    let slug = format!("{}-{}", str::slug(&name), user.id);

    identity::ensure_owned_workspace(user, &name, Some(&slug), Some(user), true)
        .await
        .map(Some)
}

async fn invitation(token: Option<&str>) -> laravel::Result<Option<WorkspaceInvitation>> {
    let Some(token) = token.filter(|token| !token.is_empty()) else {
        return Ok(None);
    };

    WorkspaceInvitation::query()
        .filter(WorkspaceInvitation::token.eq(token))
        .filter(WorkspaceInvitation::expires_at.gt(laravel::now().timestamp()))
        .first()
        .await
}

fn title_case(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            let mut characters = word.chars();
            match characters.next() {
                Some(first) => first
                    .to_uppercase()
                    .chain(characters.flat_map(char::to_lowercase))
                    .collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

fn is_filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::String(value) => !value.is_empty() && value != "0",
        _ => true,
    }
}

fn email_error(message: &str) -> laravel::Error {
    InvalidInput::new().with("email", message).into()
}
