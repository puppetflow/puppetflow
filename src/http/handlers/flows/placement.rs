use laravel::prelude::*;
use laravel::validation::{Rules, Sometimes, ValidatesRequest};

use crate::http::handlers::flows::shared::{ensure_in_workspace, resolve_workspace_folder_id, scope_rule};
use crate::http::{CurrentContext, back_with_success};
use crate::models::{Flow, User};
use crate::proprietary::policies::FlowPolicy;
use crate::services::explorer::ownership;
use crate::services::flow::placement::{self, Move, VisibilityChange};

#[laravel::input]
pub struct UpdateVisibility {
    #[validate(required)]
    visibility: String,
    folder_id: Option<String>,
    workspace_folder_id: Option<String>,
    team_id: Option<String>,
    #[validate(exists(User::id))]
    owner_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateVisibility {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules, "visibility").await
    }
}

#[laravel::input]
pub struct MoveFlow {
    folder_id: Option<String>,
    workspace_folder_id: Option<String>,
    scope: Sometimes<String>,
    team_id: Option<String>,
    change_visibility: Sometimes<bool>,
}

impl ValidatesRequest for MoveFlow {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules, "scope").await
    }
}

pub async fn update_visibility(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::update, &flow).await?;
    let input: UpdateVisibility = request.validate().await?;

    let owner_id = match input.owner_id.present().cloned().flatten().filter(|id| !id.is_empty()) {
        Some(owner_id) => {
            if !ownership::is_workspace_member(&flow.workspace_id, &owner_id).await? {
                return Err(laravel::abort_with(
                    422,
                    "The selected owner is not a member of this workspace.",
                ));
            }
            Some(owner_id)
        }
        None => None,
    };
    let change = VisibilityChange {
        visibility: input.visibility,
        owner_id,
        team_id: ownership::resolve_workspace_team_id(input.team_id.as_deref(), &flow.workspace_id).await?,
        folder_id: resolve_workspace_folder_id(input.folder_id.as_deref(), &flow.workspace_id, "folder_id").await?,
        workspace_folder_id: resolve_workspace_folder_id(
            input.workspace_folder_id.as_deref(),
            &flow.workspace_id,
            "workspace_folder_id",
        )
        .await?,
    };
    placement::update_visibility(&mut flow, &user, change).await?;

    Ok(back_with_success("Visibility updated."))
}

pub async fn move_flow(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::update, &flow).await?;
    let input: MoveFlow = request.validate().await?;

    let target = Move {
        scope: input.scope.present().cloned(),
        team_id: ownership::resolve_workspace_team_id(input.team_id.as_deref(), &flow.workspace_id).await?,
        folder_id: resolve_workspace_folder_id(input.folder_id.as_deref(), &flow.workspace_id, "folder_id").await?,
        workspace_folder_id: resolve_workspace_folder_id(
            input.workspace_folder_id.as_deref(),
            &flow.workspace_id,
            "workspace_folder_id",
        )
        .await?,
    };
    let change_visibility = input.change_visibility.present().copied().unwrap_or(false);
    placement::move_to(&mut flow, &user, target, change_visibility).await?;

    Ok(back_with_success("Flow moved."))
}
