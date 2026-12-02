use std::ops::Deref;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::auth::Auth;
use laravel::axum::extract::FromRequestParts;
use laravel::axum::http::request::Parts;

use crate::models::{User, Workspace};
use crate::proprietary::authorization::AuthorizationContext;

/// The workspace `ensure_workspace_access` opened for this request.
#[derive(Clone, Debug)]
pub struct CurrentWorkspace(pub Workspace);

impl Deref for CurrentWorkspace {
    type Target = Workspace;

    fn deref(&self) -> &Workspace {
        &self.0
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentWorkspace {
    type Rejection = laravel::Error;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> laravel::Result<Self> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(|| laravel::Error::msg("the route has no current workspace: add `ensure_workspace_access`"))
    }
}

/// The logged-in user, the current workspace and the user's authorization in it.
#[derive(Clone, Debug)]
pub struct CurrentContext {
    pub user: User,
    pub workspace: Workspace,
    pub authorization: Arc<AuthorizationContext>,
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentContext {
    type Rejection = laravel::Error;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> laravel::Result<Self> {
        let CurrentWorkspace(workspace) = CurrentWorkspace::from_request_parts(parts, state).await?;
        let user = Auth::<User>::of(parts)
            .await?
            .user()
            .await?
            .ok_or_else(|| laravel::abort(401))?;
        let authorization = AuthorizationContext::for_workspace(&user, &workspace.id).await?;

        Ok(Self {
            user,
            workspace,
            authorization,
        })
    }
}

/// Keeps the request's current workspace where code without the request, such as lazy shared
/// props, can find it.
pub(crate) async fn remember(workspace: &Workspace) {
    *slot().await.lock().unwrap_or_else(PoisonError::into_inner) = Some(workspace.clone());
}

pub(crate) async fn forget() {
    *slot().await.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

pub(crate) async fn remembered() -> Option<Workspace> {
    slot().await.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

async fn slot() -> Arc<Mutex<Option<Workspace>>> {
    laravel::once(|| async { Arc::new(Mutex::new(None)) }).await
}
