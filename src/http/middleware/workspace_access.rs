use laravel::auth::Auth;
use laravel::db::{self, col};
use laravel::http::{Method, Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;

use crate::http::current::{self, CurrentWorkspace};
use crate::http::flash::FlashMessage;
use crate::models::{User, Workspace};
use crate::proprietary::authorization::{is_instance_admin, workspace_is_expired};
use crate::proprietary::services::feature_flags;
use crate::services::auth::{identity, session};

use super::bound_model::missing_model;

/// The routes that work without a current workspace: creating the first one, and two-factor setup
/// and logout, which a workspace may require before it opens.
const BYPASS_ROUTES: [(Method, &str); 6] = [
    (Method::GET, "/workspace/create"),
    (Method::POST, "/workspace"),
    (Method::GET, "/two-factor/setup"),
    (Method::POST, "/two-factor/enable"),
    (Method::DELETE, "/two-factor/disable"),
    (Method::POST, "/logout"),
];

/// Route parameters holding workspace-owned records, with the table that holds them, under both
/// their URI names and the snake-case names that route model binding uses.
const WORKSPACE_BOUND_PARAMETERS: [(&str, &str); 10] = [
    ("flow", "flows"),
    ("dataTable", "data_tables"),
    ("data_table", "data_tables"),
    ("folder", "folders"),
    ("variable", "user_variables"),
    ("user_variable", "user_variables"),
    ("channel", "notification_channels"),
    ("notification_channel", "notification_channels"),
    ("mcpCredential", "mcp_credentials"),
    ("mcp_credential", "mcp_credentials"),
];

/// Opens the session's current workspace, or the user's preferred one, for handlers to take as
/// [`CurrentWorkspace`] or [`CurrentContext`](crate::http::CurrentContext). A bound route model
/// that names no row leaves the workspace unopened, as binding precedes this middleware in PHP.
#[middleware]
pub async fn ensure_workspace_access(auth: Auth<User>, mut request: Request, next: Next) -> laravel::Result<Response> {
    let Some(user) = auth.user().await? else {
        return Ok(Redirect::to(session::login_url()).into_response());
    };
    if is_bypass_route(&request) {
        return Ok(next.run(request).await);
    }

    let current = request.session()?.clone();
    let workspace_id = current
        .get::<String>(session::CURRENT_WORKSPACE)
        .filter(|id| !id.is_empty());
    let workspace = match workspace_id {
        None => {
            let workspace = match identity::preferred_workspace(&user).await? {
                Some(workspace) => workspace,
                None if is_instance_admin(&user) => {
                    return Ok(Redirect::to(laravel::url::to("/workspace/create")).into_response());
                }
                None => {
                    if !user.can_create_workspace {
                        laravel::abort!(
                            403,
                            "You do not belong to a workspace. Contact an administrator for access."
                        );
                    }
                    let name = format!("{}'s Workspace", user.name);

                    identity::ensure_owned_workspace(&user, &name, None, Some(&user), false).await?
                }
            };
            current.put(session::CURRENT_WORKSPACE, &workspace.id);
            identity::remember_workspace(&user, Some(&workspace)).await?;

            workspace
        }
        Some(workspace_id) => match identity::accessible_workspace(&user, &workspace_id).await? {
            Some(workspace) => workspace,
            None => {
                current.forget(session::CURRENT_WORKSPACE);

                return Ok(Redirect::to(session::dashboard_url()).into_response());
            }
        },
    };

    if !is_instance_admin(&user) && workspace_is_expired(&workspace) {
        let available = identity::member_workspaces(&user)
            .filter(Workspace::expires_at.is_null() | Workspace::expires_at.gt(laravel::now().timestamp()))
            .order_by(Workspace::name.asc())
            .first()
            .await?;
        let Some(available) = available else {
            laravel::abort!(
                403,
                "This workspace has expired. Contact the server administrator to restore access."
            );
        };
        current.put(session::CURRENT_WORKSPACE, &available.id);
        identity::remember_workspace(&user, Some(&available)).await?;

        return Ok(Redirect::to(session::dashboard_url())
            .with_error("The workspace has expired. You were switched to an available workspace.")
            .into_response());
    }

    current::remember(&workspace).await;
    if !session::safe_mode()
        && workspace.require_two_factor
        && !identity::has_two_factor_enabled(&user)
        && feature_flags::enabled("two_factor_enforcement_enabled").await?
    {
        return Ok(Redirect::to(laravel::url::to("/two-factor/setup"))
            .with_query([("forced", "1")])
            .into_response());
    }

    abort_if_bound_record_is_outside(&request, &workspace.id).await?;
    request.extensions_mut().insert(CurrentWorkspace(workspace));
    let params = request
        .current_route()
        .map(|route| route.params().to_vec())
        .unwrap_or_default();

    let response = next.run(request).await;
    if response.status() == StatusCode::NOT_FOUND && !params.is_empty() && missing_model(&params).await?.is_some() {
        current::forget().await;
    }

    Ok(response)
}

fn is_bypass_route(request: &Request) -> bool {
    let Some(route) = request.current_route() else {
        return false;
    };

    BYPASS_ROUTES
        .iter()
        .any(|(method, uri)| request.method() == method && route.uri() == *uri)
}

async fn abort_if_bound_record_is_outside(request: &Request, workspace_id: &str) -> laravel::Result<()> {
    for (parameter, table) in WORKSPACE_BOUND_PARAMETERS {
        let Some(id) = request.route(parameter) else {
            continue;
        };
        let owner: Option<Option<String>> = db::table(table).filter(col("id").eq(id)).value("workspace_id").await?;
        if let Some(owner) = owner
            && owner.as_deref() != Some(workspace_id)
        {
            laravel::abort!(404);
        }
    }

    Ok(())
}
