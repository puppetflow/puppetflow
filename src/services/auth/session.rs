use laravel::auth::Auth;
use laravel::inertia;
use laravel::prelude::*;

use crate::config::app::AppSettings;
use crate::models::User;
use crate::services::auth::identity;

pub const CURRENT_WORKSPACE: &str = "current_workspace_id";
pub const INTENDED: &str = "url.intended";
pub const IDENTITY_PROVIDER: &str = "auth.identity_provider_id";

/// Logs the user in, or hands them to the two-factor challenge first, then sends them to the page
/// they wanted.
pub async fn complete(
    auth: &Auth<User>,
    session: &Session,
    inertia_visit: bool,
    user: &User,
    remember: bool,
    identity_provider_id: Option<i64>,
) -> laravel::Result<Response> {
    match identity_provider_id {
        Some(id) => session.put(IDENTITY_PROVIDER, id),
        None => session.forget(IDENTITY_PROVIDER),
    }

    if !safe_mode() && identity::has_two_factor_enabled(user) {
        start_two_factor_challenge(session, user, remember, None);
        return Ok(Redirect::to(two_factor_challenge_url()).into_response());
    }

    log_in(auth, session, user, remember).await?;

    if let Some(workspace) = identity::preferred_workspace(user).await? {
        session.put(CURRENT_WORKSPACE, &workspace.id);
        identity::remember_workspace(user, Some(&workspace)).await?;
    }

    let intended = session
        .pull::<String>(INTENDED)
        .filter(|intended| is_internal_path(intended))
        .unwrap_or_else(dashboard_url);

    redirect_to(inertia_visit, &intended)
}

pub async fn log_in(auth: &Auth<User>, session: &Session, user: &User, remember: bool) -> laravel::Result<()> {
    auth.login(user).remember(remember).await?;
    session.regenerate()
}

pub fn start_two_factor_challenge(session: &Session, user: &User, remember: bool, workspace_id: Option<&str>) {
    session.put("login.id", &user.id);
    session.put("login.remember", remember);
    if let Some(workspace_id) = workspace_id {
        session.put("login.workspace_id", workspace_id);
    }
    session.put("login.two_factor_attempts", 0);
}

pub fn clear_pending_login(session: &Session) {
    for key in [
        "login.id",
        "login.remember",
        "login.workspace_id",
        "login.two_factor_attempts",
    ] {
        session.forget(key);
    }
}

/// The page saved before the login, or the dashboard.
pub fn pull_intended(session: &Session) -> String {
    session.pull::<String>(INTENDED).unwrap_or_else(dashboard_url)
}

/// An Inertia visit leaves with a full page load, anything else with a plain redirect.
pub fn redirect_to(inertia_visit: bool, url: &str) -> laravel::Result<Response> {
    if inertia_visit {
        return Ok(inertia::location(url)?.into_response());
    }

    Ok(Redirect::to(url).into_response())
}

pub fn is_internal_path(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//")
}

pub fn safe_mode() -> bool {
    laravel::config().section::<AppSettings>().safe_mode
}

pub fn dashboard_url() -> String {
    laravel::url::to("/")
}

pub fn login_url() -> String {
    laravel::url::to("/login")
}

pub fn register_url() -> String {
    laravel::url::to("/register")
}

pub fn two_factor_challenge_url() -> String {
    laravel::url::to("/two-factor/challenge")
}
