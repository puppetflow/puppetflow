use laravel::prelude::*;
use laravel::validation::{Rules, Sometimes, ValidatesRequest};
use serde_json::json;

use crate::http::handlers::flows::shared::{editor_url, ensure_in_workspace, resolve_workspace_folder_id, scope_rule};
use crate::http::{CurrentContext, FlashMessage};
use crate::models::Flow;
use crate::proprietary::policies::FlowPolicy;
use crate::services::explorer::ownership;
use crate::services::flow::duplication::{self, DuplicateAttributes};

#[laravel::input]
pub struct DuplicateFlow {
    #[validate(max_length(128))]
    name: Sometimes<String>,
    description: Sometimes<Option<String>>,
    visibility: Sometimes<String>,
    folder_id: Sometimes<Option<String>>,
    workspace_folder_id: Sometimes<Option<String>>,
    team_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for DuplicateFlow {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules, "visibility").await
    }
}

pub async fn duplicate(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Response> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::view, &flow).await?;
    user.authorize(FlowPolicy::create, ()).await?;
    let input: DuplicateFlow = request.validate().await?;

    let folder_id = match input.folder_id {
        Sometimes::Present(id) => {
            Some(resolve_workspace_folder_id(id.as_deref(), &flow.workspace_id, "folder_id").await?)
        }
        Sometimes::Missing => None,
    };
    let workspace_folder_id = match input.workspace_folder_id {
        Sometimes::Present(id) => {
            Some(resolve_workspace_folder_id(id.as_deref(), &flow.workspace_id, "workspace_folder_id").await?)
        }
        Sometimes::Missing => None,
    };
    let team_id = match input.team_id {
        Sometimes::Present(id) => Some(ownership::resolve_workspace_team_id(id.as_deref(), &flow.workspace_id).await?),
        Sometimes::Missing => None,
    };
    let attributes = DuplicateAttributes {
        name: input.name.present().cloned(),
        description: input.description.present().cloned(),
        visibility: input.visibility.present().cloned(),
        folder_id,
        workspace_folder_id,
        team_id,
    };
    let copy = duplication::duplicate(&flow, &user, &workspace.id, attributes).await?;

    let url = editor_url(&copy);
    if request.expects_json() {
        return Ok(Json(json!({
            "message": "Flow duplicated.",
            "url": url,
            "flow": { "id": copy.id, "name": copy.name },
        }))
        .into_response());
    }

    Ok(Redirect::to(url).with_success("Flow duplicated.").into_response())
}
