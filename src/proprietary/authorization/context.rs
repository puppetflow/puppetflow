// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::db::{self, col};
use laravel::http::{Next, Request, Response, middleware};
use laravel::session::Session;

use crate::models::User;
use crate::proprietary::authorization::is_instance_admin;
use crate::proprietary::services::feature_flags;

#[derive(Clone, Debug)]
pub struct AuthorizationContext {
    pub user: User,
    pub workspace_id: String,
    pub is_workspace_member: bool,
    pub workspace_role: Option<String>,
    pub team_ids: Vec<String>,
    pub workspace_sharing_enabled: bool,
    pub teams_enabled: bool,
}

impl AuthorizationContext {
    /// Memoized for the current request, job or command.
    pub async fn for_workspace(user: &User, workspace_id: &str) -> laravel::Result<Arc<Self>> {
        if let Some(context) = Self::cached_for(user, workspace_id).await {
            return Ok(context);
        }

        let context = Arc::new(Self::build(user, workspace_id).await?);
        state()
            .await
            .contexts()
            .insert(key(user, workspace_id), Arc::clone(&context));

        Ok(context)
    }

    pub async fn cached_for(user: &User, workspace_id: &str) -> Option<Arc<Self>> {
        state().await.contexts().get(&key(user, workspace_id)).cloned()
    }

    /// The context of the session's current workspace, or of `workspace_id` without one.
    pub async fn for_current_or(user: &User, workspace_id: &str) -> laravel::Result<Arc<Self>> {
        match current_workspace_id().await {
            Some(current) => Self::for_workspace(user, &current).await,
            None => Self::for_workspace(user, workspace_id).await,
        }
    }

    pub async fn forget_all() {
        state().await.contexts().clear();
    }

    pub fn is_instance_admin(&self) -> bool {
        is_instance_admin(&self.user)
    }

    pub fn has_team(&self, team_id: Option<&str>) -> bool {
        team_id.is_some_and(|team_id| self.team_ids.iter().any(|id| id == team_id))
    }

    async fn build(user: &User, workspace_id: &str) -> laravel::Result<Self> {
        let role: Option<String> = db::table("user_workspace")
            .filter(col("user_id").eq(user.id.as_str()))
            .filter(col("workspace_id").eq(workspace_id))
            .value("role")
            .await?;

        let team_ids: Vec<String> = db::table("team_user")
            .join(
                "workspace_teams",
                col("workspace_teams.id").eq(col("team_user.team_id")),
            )
            .filter(col("team_user.user_id").eq(user.id.as_str()))
            .filter(col("workspace_teams.workspace_id").eq(workspace_id))
            .pluck("team_user.team_id")
            .await?;

        Ok(Self {
            user: user.clone(),
            workspace_id: workspace_id.to_owned(),
            is_workspace_member: role.is_some(),
            workspace_role: role,
            team_ids: team_ids.into_iter().filter(|id| !id.is_empty()).collect(),
            workspace_sharing_enabled: feature_flags::workspace_sharing_enabled().await?,
            teams_enabled: feature_flags::teams_enabled().await?,
        })
    }
}

/// Lets policies read the session's current workspace, which they can't take as an argument.
/// Runs in the `web` group, after the session has started.
#[middleware]
pub async fn share_session_with_policies(request: Request, next: Next) -> Response {
    if let Ok(session) = request.session() {
        remember_session(session).await;
    }

    next.run(request).await
}

pub async fn remember_session(session: &Session) {
    *state().await.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(session.clone());
}

async fn current_workspace_id() -> Option<String> {
    let session = state()
        .await
        .session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;

    session
        .get::<String>("current_workspace_id")
        .filter(|id| !id.is_empty())
}

#[derive(Default)]
struct State {
    contexts: Mutex<HashMap<(String, String), Arc<AuthorizationContext>>>,
    session: Mutex<Option<Session>>,
}

impl State {
    fn contexts(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Arc<AuthorizationContext>>> {
        self.contexts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn state() -> Arc<State> {
    laravel::once(|| async { Arc::new(State::default()) }).await
}

fn key(user: &User, workspace_id: &str) -> (String, String) {
    (user.id.clone(), workspace_id.to_owned())
}
