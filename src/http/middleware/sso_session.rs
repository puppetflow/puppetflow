// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};
use serde_json::Value;

use crate::models::User;
use crate::proprietary::models::IdentityProvider;
use crate::services::auth::session;

/// Signs out a user who logged in through an identity provider that has since been disabled.
#[middleware]
pub async fn ensure_active_sso_session(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    let Ok(current) = request.session() else {
        return Ok(next.run(request).await);
    };
    let provider_id = current
        .get::<Value>(session::IDENTITY_PROVIDER)
        .and_then(|id| numeric_id(&id));
    let Some(provider_id) = provider_id else {
        return Ok(next.run(request).await);
    };
    if !auth.check().await? {
        return Ok(next.run(request).await);
    }

    let provider_is_active = IdentityProvider::query()
        .filter(IdentityProvider::id.eq(provider_id))
        .filter(IdentityProvider::is_enabled.eq(true))
        .filter(IdentityProvider::validated_at.is_not_null())
        .exists()
        .await?;
    if provider_is_active {
        return Ok(next.run(request).await);
    }

    auth.logout().await?;
    current.invalidate()?;
    current.regenerate_token()?;

    session::redirect_to(request.header("x-inertia").is_some(), &session::login_url())
}

fn numeric_id(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| number.as_f64().map(|float| float as i64)),
        Value::String(string) => string.trim().parse::<f64>().ok().map(|float| float as i64),
        _ => None,
    }
}
