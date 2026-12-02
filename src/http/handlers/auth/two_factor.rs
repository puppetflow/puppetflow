use laravel::auth::{Auth, Authenticated};
use laravel::hash::{self, Password};
use laravel::inertia::{self, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

use super::inertia_visit;
use super::register::is_truthy;
use crate::http::FlashMessage;
use crate::models::{User, Workspace};
use crate::services::auth::{identity, session, two_factor};
use crate::services::branding;

const MAX_CHALLENGE_ATTEMPTS: i64 = 10;

#[laravel::query]
pub struct SetupQuery {
    forced: Option<String>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct EnableTwoFactor {
    #[validate(
        required,
        min_length(6).message("The :attribute field must be 6 characters."),
        max_length(6).message("The :attribute field must be 6 characters."),
    )]
    code: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct DisableTwoFactor {
    #[validate(required)]
    password: Password,
}

#[laravel::input]
#[validate(anyone)]
pub struct ChallengeAnswer {
    code: Option<String>,
    recovery_code: Option<String>,
}

pub async fn setup(
    Authenticated(mut user): Authenticated<User>,
    current: Session,
    Query(query): Query<SetupQuery>,
) -> laravel::Result<Response> {
    let forced = is_truthy(query.forced.as_deref());
    let recovery_codes = current.get::<Value>("recovery_codes").filter(Value::is_array);

    if identity::has_two_factor_enabled(&user) {
        let Some(recovery_codes) = recovery_codes else {
            return Ok(Redirect::to(laravel::url::to("/profile")).into_response());
        };

        return Ok(inertia::render(
            "Auth/TwoFactorSetup/TwoFactorSetup",
            props! { qrSvg => "", secret => "", forced => forced, recoveryCodes => recovery_codes },
        )
        .into_response());
    }

    let secret = two_factor::generate_secret();
    update!(user {
        two_factor_secret: Some(secret.clone())
    })
    .await?;
    let otpauth_url = two_factor::otpauth_url(&branding::current().await?.name, &user.email, &secret);

    Ok(inertia::render(
        "Auth/TwoFactorSetup/TwoFactorSetup",
        props! {
            qrSvg => two_factor::qr_svg(&otpauth_url),
            secret => secret,
            forced => forced,
            recoveryCodes => Value::Null,
        },
    )
    .into_response())
}

pub async fn enable(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<EnableTwoFactor>,
) -> laravel::Result<Redirect> {
    let Some(secret) = user
        .two_factor_secret
        .as_ref()
        .map(|secret| secret.to_string())
        .filter(|secret| !secret.is_empty())
    else {
        return Ok(Redirect::back().with_errors(InvalidInput::new().with("code", "Please start the setup first.")));
    };

    if !two_factor::verify(&secret, &form.code) {
        return Ok(Redirect::back().with_errors(InvalidInput::new().with("code", "Invalid verification code.")));
    }

    let recovery_codes = two_factor::recovery_codes();
    update!(user {
        two_factor_confirmed_at: Some(laravel::now().timestamp()),
        two_factor_recovery_codes: Some(serde_json::to_string(&recovery_codes)?),
    })
    .await?;

    Ok(Redirect::back()
        .with_success("Two-factor authentication enabled.")
        .with("recovery_codes", recovery_codes))
}

pub async fn disable(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<DisableTwoFactor>,
) -> laravel::Result<Redirect> {
    if !hash::check(&form.password, &user.password).await {
        return Ok(Redirect::back().with_errors(InvalidInput::new().with("password", "Incorrect password.")));
    }

    update!(user {
        two_factor_secret: None::<String>,
        two_factor_recovery_codes: None::<String>,
        two_factor_confirmed_at: None,
    })
    .await?;

    Ok(Redirect::back().with_success("Two-factor authentication disabled."))
}

pub async fn challenge(current: Session) -> laravel::Result<Response> {
    if attempts(&current) >= MAX_CHALLENGE_ATTEMPTS {
        return Ok(too_many_attempts(&current).into_response());
    }

    if !current.has("login.id") {
        return Ok(Redirect::to(session::login_url()).into_response());
    }

    Ok(inertia::render("Auth/TwoFactorChallenge/TwoFactorChallenge", props! {}).into_response())
}

pub async fn verify(auth: Auth<User>, current: Session, request: Request) -> laravel::Result<Response> {
    if attempts(&current) >= MAX_CHALLENGE_ATTEMPTS {
        return Ok(too_many_attempts(&current).into_response());
    }

    let answer: ChallengeAnswer = request.validate().await?;
    let user_id = current.get::<String>("login.id").filter(|id| !id.is_empty());
    let remember = current.get::<Value>("login.remember") == Some(Value::Bool(true));
    let workspace_id = current.get::<String>("login.workspace_id").filter(|id| !id.is_empty());

    let Some(user_id) = user_id else {
        return Ok(Redirect::to(session::login_url()).into_response());
    };
    let mut user = User::find_or_fail(user_id).await?;

    if let Some(recovery_code) = answer.recovery_code.filter(|code| !code.is_empty()) {
        if !use_recovery_code(&mut user, &recovery_code).await? {
            record_failed_challenge(&current);
            return Ok(Redirect::back()
                .with_errors(InvalidInput::new().with("recovery_code", "Invalid recovery code."))
                .into_response());
        }
    } else {
        let Some(code) = answer.code.filter(|code| !code.is_empty()) else {
            return Ok(Redirect::back()
                .with_errors(InvalidInput::new().with("code", "Please enter a code."))
                .into_response());
        };
        let secret = user
            .two_factor_secret
            .as_ref()
            .map(|secret| secret.to_string())
            .unwrap_or_default();
        if !two_factor::verify(&secret, &code) {
            record_failed_challenge(&current);
            return Ok(Redirect::back()
                .with_errors(InvalidInput::new().with("code", "Invalid authentication code."))
                .into_response());
        }
    }

    session::clear_pending_login(&current);
    session::log_in(&auth, &current, &user, remember).await?;

    let mut workspace = match &workspace_id {
        Some(id) => Workspace::find(id.clone()).await?,
        None => None,
    };
    if let Some(candidate) = &workspace
        && !identity::is_admin(&user)
        && !identity::belongs_to_workspace(&user, &candidate.id).await?
    {
        workspace = None;
    }
    if workspace.is_none() {
        workspace = identity::preferred_workspace(&user).await?;
    }
    if let Some(workspace) = &workspace {
        current.put(session::CURRENT_WORKSPACE, &workspace.id);
        identity::remember_workspace(&user, Some(workspace)).await?;
    }

    session::redirect_to(inertia_visit(&request), &session::pull_intended(&current))
}

async fn use_recovery_code(user: &mut User, code: &str) -> laravel::Result<bool> {
    let stored = user
        .two_factor_recovery_codes
        .as_ref()
        .map(|codes| codes.to_string())
        .unwrap_or_default();
    let mut codes: Vec<String> = match serde_json::from_str::<Value>(&stored) {
        Ok(Value::Array(codes)) => codes
            .into_iter()
            .filter_map(|code| code.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };

    let Some(index) = codes.iter().position(|candidate| candidate == code) else {
        return Ok(false);
    };
    codes.remove(index);

    update!(user {
        two_factor_recovery_codes: Some(serde_json::to_string(&codes)?)
    })
    .await?;

    Ok(true)
}

fn attempts(current: &Session) -> i64 {
    match current.get::<Value>("login.two_factor_attempts") {
        Some(Value::Number(number)) => number.as_i64().unwrap_or_default(),
        Some(Value::String(text)) => text.parse().unwrap_or_default(),
        _ => 0,
    }
}

fn record_failed_challenge(current: &Session) {
    current.put("login.two_factor_attempts", attempts(current) + 1);
}

fn too_many_attempts(current: &Session) -> Redirect {
    session::clear_pending_login(current);

    Redirect::to(session::login_url())
        .with_errors(InvalidInput::new().with("code", "Too many authentication attempts. Please sign in again."))
}
