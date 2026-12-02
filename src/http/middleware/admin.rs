use laravel::auth::Auth;
use laravel::http::{Next, Request, Response, middleware};

use crate::models::User;
use crate::proprietary::authorization::is_instance_admin;

#[middleware]
pub async fn ensure_admin(auth: Auth<User>, request: Request, next: Next) -> laravel::Result<Response> {
    if !auth.user().await?.is_some_and(|user| is_instance_admin(&user)) {
        laravel::abort!(403, "Admin access required.");
    }

    Ok(next.run(request).await)
}
