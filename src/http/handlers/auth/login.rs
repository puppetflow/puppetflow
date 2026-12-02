use laravel::auth::Auth;
use laravel::hash::{self, Password};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, ValidRequest};

use super::{RedirectQuery, inertia_visit, remember_intended};
use crate::config::services::{SocialAuth, Socialite};
use crate::models::{Setting, User};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::sso::{ldap, provider, resolver};
use crate::services::auth::{identity, safe_mode, session};

#[laravel::input]
#[validate(anyone)]
pub struct LoginForm {
    #[validate(required, email, max_length(255))]
    email: String,
    #[validate(required, max_length(10000))]
    password: Password,
    #[serde(default)]
    #[allow(dead_code)]
    remember: Option<bool>,
}

#[laravel::auth::page(login)]
pub async fn show(auth: Auth<User>, current: Session, Query(query): Query<RedirectQuery>) -> laravel::Result<Response> {
    remember_intended(&current, query.redirect.as_deref());

    if safe_mode::authenticate(&auth, &current).await?.is_some() {
        return Ok(Redirect::to(session::pull_intended(&current)).into_response());
    }

    if !User::query().exists().await? {
        return Ok(Redirect::to(session::register_url()).into_response());
    }

    let config = laravel::config();
    let social_enabled = config.section::<SocialAuth>().enabled;
    let socialite = config.section::<Socialite>();
    let sso_enabled = feature_flags::enabled("sso_enabled").await?;

    Ok(inertia::render(
        "Auth/Login/Login",
        props! {
            socialProviders => serde_json::json!({
                "google": social_enabled && socialite.google.enabled,
                "github": social_enabled && socialite.github.enabled,
            }),
            ssoProviders => serde_json::json!({
                "saml": sso_enabled && provider::provider(provider::SAML, true).await?.is_some(),
                "ldap": sso_enabled && provider::provider(provider::LDAP, true).await?.is_some(),
            }),
        },
    )
    .into_response())
}

pub async fn store(auth: Auth<User>, current: Session, form: ValidRequest<LoginForm>) -> laravel::Result<Response> {
    let inertia_visit = inertia_visit(form.request());
    let email = crate::support::identity_email::normalize(&form.email);
    let remember = true;

    let mut user = None;
    if !Setting::magic_link_enabled().await? {
        if let Some(candidate) = identity::find_user_by_email(&email).await?
            && hash::check(&form.password, &candidate.password).await
        {
            user = Some(candidate);
        }
    }

    if let Some(user) = user {
        if session::safe_mode() {
            session::log_in(&auth, &current, &user, remember).await?;
            safe_mode::authenticate(&auth, &current).await?;

            return session::redirect_to(inertia_visit, &session::pull_intended(&current));
        }

        return session::complete(&auth, &current, inertia_visit, &user, remember, None).await;
    }

    if !session::safe_mode()
        && feature_flags::enabled("sso_enabled").await?
        && let Some(provider) = provider::provider(provider::LDAP, true).await?
    {
        let attempt = async {
            let identity = ldap::authenticate(&provider, &email, form.password.as_str()).await?;
            resolver::resolve(&provider, &identity.subject, &identity.email, &identity.name).await
        }
        .await;
        match attempt {
            Ok(None) => {
                return Ok(Redirect::to(session::register_url())
                    .with_query([("submitted", "1")])
                    .into_response());
            }
            Ok(Some(user)) => {
                return session::complete(&auth, &current, inertia_visit, &user, remember, Some(provider.id)).await;
            }
            Err(error) if error.is::<InvalidInput>() => {}
            Err(error) => return Err(error),
        }
    }

    Err(InvalidInput::new()
        .with("email", "The provided credentials do not match our records.")
        .into())
}

pub async fn destroy(auth: Auth<User>, current: Session, request: Request) -> laravel::Result<Response> {
    auth.logout().await?;
    current.invalidate()?;
    current.regenerate_token()?;

    session::redirect_to(inertia_visit(&request), &session::login_url())
}
