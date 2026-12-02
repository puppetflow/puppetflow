use laravel::auth::{Auth, Authenticate};
use laravel::http::{Method, Next, Request, Response, middleware};
use laravel::prelude::*;

use crate::models::User;
use crate::services::auth::{safe_mode, session};

/// Lets only logged-in users through. A browser guest is sent to the login page with the page it
/// wanted as `redirect`, except in safe mode, where the guest is signed in as the safe-mode admin.
#[middleware]
pub async fn authenticate(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    if auth.check().await? {
        return Ok(next.run(request).await);
    }
    if request.expects_json() {
        return Authenticate.handle(request, next).await;
    }

    let current = request.session()?.clone();
    if safe_mode::authenticate(&auth, &current).await?.is_some() {
        let intended = current
            .pull::<String>(session::INTENDED)
            .unwrap_or_else(|| crate::support::php_input::full_url(&request.full_url()));

        return Ok(Redirect::to(intended).into_response());
    }

    let intended = if *request.method() == Method::GET && request.current_route().is_some() {
        Some(crate::support::php_input::full_url(&request.full_url()))
    } else {
        current.previous_url()
    };
    if let Some(intended) = intended {
        current.put(session::INTENDED, intended);
    }

    Ok(Redirect::to(session::login_url())
        .with_query([("redirect", crate::support::php_input::full_url(&request.full_url()))])
        .into_response())
}
