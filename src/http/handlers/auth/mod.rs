pub mod email_auth;
pub mod login;
pub mod register;
pub mod social;
pub mod two_factor;

use laravel::prelude::*;

use crate::services::auth::session;

#[laravel::query]
pub struct RedirectQuery {
    redirect: Option<String>,
}

pub(crate) fn inertia_visit(request: &Request) -> bool {
    request.header("x-inertia").is_some()
}

/// Keeps the internal page a guest asked for, to open after signing in.
fn remember_intended(current: &Session, redirect: Option<&str>) {
    if let Some(redirect) = redirect.filter(|redirect| session::is_internal_path(redirect)) {
        current.put(session::INTENDED, redirect);
    }
}
