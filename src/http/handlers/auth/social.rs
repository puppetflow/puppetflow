use laravel::auth::Auth;
use laravel::auth::social::{self as oauth, Provider};
use laravel::db;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::Value;

use crate::models::User;
use crate::services::auth::identity::{self, NewUser};
use crate::services::auth::{session, social};
use crate::support::identity_email;

pub async fn redirect(current: Session, Params(provider): Params<String>) -> laravel::Result<Redirect> {
    let provider = supported_provider(&provider)?;
    current.put("login.remember", true);

    oauth::redirect(provider)
}

pub async fn callback(
    auth: Auth<User>,
    current: Session,
    Params(provider): Params<String>,
) -> laravel::Result<Redirect> {
    let provider_name = provider;
    let provider = supported_provider(&provider_name)?;

    let Ok(profile) = oauth::user(provider).await else {
        return Ok(login_error("Unable to authenticate with the selected provider."));
    };
    let Some(email) = profile
        .email
        .as_ref()
        .map(|email| email.address.clone())
        .filter(|email| !email.is_empty())
    else {
        return Ok(login_error("The selected provider did not return an email address."));
    };
    let social_user = SocialUser {
        column: provider_name.as_str(),
        id: profile.id.clone(),
        email: identity_email::normalize(&email),
        name: profile
            .name
            .clone()
            .filter(|name| !name.is_empty())
            .or_else(|| profile.nickname.clone().filter(|nickname| !nickname.is_empty())),
    };

    if !can_create_user(&social_user).await? {
        return Ok(login_error("No account exists for this email address."));
    }

    let resolved = db::transaction_with_attempts(3, async |_| {
        identity::role_for_self_registration(Some(&social_user.email)).await?;
        if !can_create_user(&social_user).await? {
            return Err(InvalidInput::new()
                .with("email", "No account exists for this email address.")
                .into());
        }

        resolve_user(&social_user).await
    })
    .await;
    let user = match resolved {
        Ok(user) => user,
        Err(error) if error.to_string().contains("users_email") => {
            return Err(InvalidInput::new()
                .with("email", "An account already exists for this email address.")
                .into());
        }
        Err(error) => return Err(error),
    };

    let remember = current
        .pull::<Value>("login.remember")
        .is_none_or(|remember| remember == Value::Bool(true));

    if !session::safe_mode() && identity::has_two_factor_enabled(&user) {
        session::start_two_factor_challenge(&current, &user, remember, None);
        return Ok(Redirect::to(session::two_factor_challenge_url()));
    }

    session::log_in(&auth, &current, &user, remember).await?;
    set_current_workspace(&current, &user).await?;

    Ok(Redirect::to(session::pull_intended(&current)))
}

struct SocialUser<'a> {
    column: &'a str,
    id: String,
    email: String,
    name: Option<String>,
}

async fn resolve_user(social_user: &SocialUser<'_>) -> laravel::Result<User> {
    if let Some(user) = find_by_provider_id(social_user).await? {
        return Ok(user);
    }

    if let Some(mut user) = User::first_where(User::email.eq(&social_user.email)).await? {
        let verified_at = user.email_verified_at.unwrap_or_else(|| laravel::now().timestamp());
        let id = Some(social_user.id.clone());
        if social_user.column == "google" {
            update!(user {
                google_id: id,
                email_verified_at: Some(verified_at)
            })
            .await?;
        } else {
            update!(user {
                github_id: id,
                email_verified_at: Some(verified_at)
            })
            .await?;
        }

        return Ok(user);
    }

    let name = social_user
        .name
        .clone()
        .unwrap_or_else(|| social_user.email.split('@').next().unwrap_or_default().to_owned());
    let role = identity::role_for_self_registration(None).await?;
    let mut user = identity::create_user(NewUser {
        name: &name,
        email: &social_user.email,
        password: identity::random_password().await?,
        role,
        timezone: None,
        can_create_workspace: None,
    })
    .await?;
    let id = Some(social_user.id.clone());
    let verified_at = Some(laravel::now().timestamp());
    if social_user.column == "google" {
        update!(user {
            google_id: id,
            email_verified_at: verified_at
        })
        .await?;
    } else {
        update!(user {
            github_id: id,
            email_verified_at: verified_at
        })
        .await?;
    }

    let workspace =
        identity::ensure_owned_workspace(&user, &format!("{}'s Workspace", user.name), None, Some(&user), true).await?;
    identity::remember_workspace(&user, Some(&workspace)).await?;

    Ok(user)
}

async fn can_create_user(social_user: &SocialUser<'_>) -> laravel::Result<bool> {
    if find_by_provider_id(social_user).await?.is_some()
        || User::query()
            .filter(User::email.eq(&social_user.email))
            .exists()
            .await?
    {
        return Ok(true);
    }

    Ok(!User::query().exists().await?)
}

async fn find_by_provider_id(social_user: &SocialUser<'_>) -> laravel::Result<Option<User>> {
    let id = social_user.id.as_str();
    let condition = if social_user.column == "google" {
        User::google_id.eq(id)
    } else {
        User::github_id.eq(id)
    };

    User::first_where(condition).await
}

async fn set_current_workspace(current: &Session, user: &User) -> laravel::Result<()> {
    let workspace = match identity::preferred_workspace(user).await? {
        Some(workspace) => workspace,
        None => {
            if !identity::is_admin(user) && !user.can_create_workspace {
                current.forget(session::CURRENT_WORKSPACE);
                return Ok(());
            }

            identity::ensure_owned_workspace(user, &format!("{}'s Workspace", user.name), None, Some(user), true)
                .await?
        }
    };

    current.put(session::CURRENT_WORKSPACE, &workspace.id);
    identity::remember_workspace(user, Some(&workspace)).await
}

fn supported_provider(provider: &str) -> laravel::Result<Provider> {
    if !social::PROVIDERS.contains(&provider) || !social::enabled(provider) {
        laravel::abort!(404);
    }

    Ok(if provider == "google" {
        Provider::GOOGLE
    } else {
        Provider::GITHUB
    })
}

fn login_error(message: &str) -> Redirect {
    Redirect::to(session::login_url()).with_errors(InvalidInput::new().with("email", message))
}
