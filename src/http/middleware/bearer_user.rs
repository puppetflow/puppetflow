use laravel::auth::{Authenticate, RequestGuard};
use laravel::container::singleton;
use laravel::http::{Middleware, Next, Request, Response};

use crate::models::User;

/// The user that a bearer credential (an API key or an MCP access token) belongs to.
#[derive(Clone)]
struct BearerUser(User);

/// Hands the user a bearer middleware found to `Auth<User>`, `Authenticated<User>` and
/// `request.user()`.
#[singleton]
pub struct BearerGuard;

impl RequestGuard for BearerGuard {
    type User = User;

    async fn user(&self, request: &Request) -> laravel::Result<Option<User>> {
        Ok(request.extension::<BearerUser>().map(|bearer| bearer.0.clone()))
    }
}

pub(super) async fn authenticate_as(user: User, mut request: Request, next: Next) -> laravel::Result<Response> {
    request.extensions_mut().insert(BearerUser(user));

    Authenticate::via::<BearerGuard>().handle(request, next).await
}
