use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};

use crate::models::User;
use crate::services::auth::safe_mode;

/// In safe mode, every web request runs as the safe-mode administrator.
#[middleware]
pub async fn authenticate_safe_mode_user(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    if let Ok(session) = request.session() {
        safe_mode::authenticate(&auth, session).await?;
    }

    Ok(next.run(request).await)
}
