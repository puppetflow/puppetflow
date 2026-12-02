// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::auth::{Auth, Authenticated};
use laravel::hash;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, ValidRequest};
use serde_json::Value;

use crate::http::FlashMessage;
use crate::http::handlers::auth::inertia_visit;
use crate::models::User;
use crate::proprietary::models::{IdentityProvider, UserExternalIdentity};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::sso::saml::AcsInput;
use crate::proprietary::services::sso::{ldap, provider, resolver, saml};
use crate::services::auth::session;

#[laravel::input]
#[validate(anyone)]
pub struct LdapLoginForm {
    #[validate(required, max_length(255))]
    login: String,
    #[validate(required, max_length(10000))]
    password: String,
    #[allow(dead_code)]
    remember: Option<bool>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct LdapLinkForm {
    #[validate(required, max_length(255))]
    login: String,
    #[validate(required, max_length(10000))]
    password: String,
}

#[laravel::input]
pub struct AcsForm {
    #[serde(rename = "SAMLResponse")]
    saml_response: Option<String>,
    #[serde(rename = "RelayState")]
    relay_state: Option<String>,
}

#[laravel::query]
pub struct AcsQuery {
    state: Option<String>,
}

#[laravel::input]
pub struct UnlinkForm {
    current_password: Option<String>,
}

pub async fn saml_redirect(current: Session) -> laravel::Result<Redirect> {
    let provider = ready(provider::SAML).await?;
    current.put("login.remember", true);

    Ok(Redirect::to(saml::redirect_url(&provider, None).await?))
}

pub async fn saml_link(Authenticated(user): Authenticated<User>) -> laravel::Result<Redirect> {
    let provider = ready(provider::SAML).await?;

    Ok(Redirect::to(saml::redirect_url(&provider, Some(&user.id)).await?))
}

pub async fn saml_acs(
    auth: Auth<User>,
    current: Session,
    Query(query): Query<AcsQuery>,
    request: Request,
) -> laravel::Result<Response> {
    let provider = ready(provider::SAML).await?;
    let form: AcsForm = request.parse()?;
    let identity = saml::consume(
        &provider,
        AcsInput {
            state: query.state,
            relay_state: form.relay_state,
            saml_response: form.saml_response,
        },
    )
    .await?;

    if let Some(user_id) = identity.linking_user_id.as_deref() {
        let user = User::find_or_fail(user_id).await?;
        resolver::link(&user, &provider, &identity.subject, &identity.email).await?;

        return Ok(Redirect::to(laravel::url::to("/profile"))
            .with_query([("tab", "security")])
            .with_success("SAML identity linked.")
            .into_response());
    }

    let Some(user) = resolver::resolve(&provider, &identity.subject, &identity.email, &identity.name).await? else {
        return Ok(registration_submitted().into_response());
    };
    let remember = current
        .pull::<Value>("login.remember")
        .is_none_or(|remember| remember == Value::Bool(true));

    session::complete(&auth, &current, false, &user, remember, Some(provider.id)).await
}

pub async fn saml_metadata() -> laravel::Result<Response> {
    let provider = configured(provider::SAML).await?;

    Ok(saml::metadata(&provider)
        .into_response()
        .with_headers([("content-type", "application/samlmetadata+xml")]))
}

pub async fn ldap_login(
    auth: Auth<User>,
    current: Session,
    form: ValidRequest<LdapLoginForm>,
) -> laravel::Result<Response> {
    let inertia_visit = inertia_visit(form.request());
    let provider = ready(provider::LDAP).await?;
    let identity = ldap::authenticate(&provider, &form.login, &form.password).await?;
    let Some(user) = resolver::resolve(&provider, &identity.subject, &identity.email, &identity.name).await? else {
        return Ok(registration_submitted().into_response());
    };

    session::complete(&auth, &current, inertia_visit, &user, true, Some(provider.id)).await
}

pub async fn ldap_link(
    Authenticated(user): Authenticated<User>,
    Valid(form): Valid<LdapLinkForm>,
) -> laravel::Result<Redirect> {
    let provider = ready(provider::LDAP).await?;
    let identity = ldap::authenticate(&provider, &form.login, &form.password).await?;
    resolver::link(&user, &provider, &identity.subject, &identity.email).await?;

    Ok(Redirect::back().with_success("LDAP identity linked."))
}

pub async fn unlink(
    Authenticated(user): Authenticated<User>,
    Params(kind): Params<String>,
    request: Request,
) -> laravel::Result<Redirect> {
    let provider = configured(&kind).await?;
    let identity = UserExternalIdentity::query()
        .filter(UserExternalIdentity::user_id.eq(&user.id))
        .filter(UserExternalIdentity::identity_provider_id.eq(provider.id))
        .first()
        .await?
        .or_abort(404)?;

    let identities = UserExternalIdentity::query()
        .filter(UserExternalIdentity::user_id.eq(&user.id))
        .count()
        .await?;
    if identities == 1 && user.google_id.is_none() && user.github_id.is_none() {
        let form: UnlinkForm = request.parse()?;
        let Some(password) = form.current_password else {
            return Err(InvalidInput::new()
                .with("current_password", "The current password field is required.")
                .into());
        };
        if !hash::check(&password, &user.password).await {
            return Err(InvalidInput::new()
                .with("current_password", "The password is incorrect.")
                .into());
        }
    }

    identity.delete().await?;

    Ok(Redirect::back().with_success(format!("{} identity unlinked.", kind.to_uppercase())))
}

fn registration_submitted() -> Redirect {
    Redirect::to(session::register_url()).with_query([("submitted", "1")])
}

async fn ready(kind: &str) -> laravel::Result<IdentityProvider> {
    feature_flags::abort_if_disabled("sso_enabled").await?;

    provider::provider(kind, true).await?.or_abort(404)
}

async fn configured(kind: &str) -> laravel::Result<IdentityProvider> {
    feature_flags::abort_if_disabled("sso_enabled").await?;
    if !provider::TYPES.contains(&kind) {
        laravel::abort!(404);
    }

    provider::provider(kind, false).await?.or_abort(404)
}
