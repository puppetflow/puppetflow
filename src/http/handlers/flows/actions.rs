use laravel::db;
use laravel::prelude::*;
use laravel::validation::{DatabaseRules, Rule, Rules, Sometimes, ValidatesRequest};
use serde_json::Value;

use crate::http::handlers::flows::shared::{ensure_in_workspace, scope_rule};
use crate::http::{CurrentContext, back_with_success};
use crate::models::{Flow, FlowAction, User};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::{FlowActionPolicy, FlowPolicy};
use crate::services::explorer::ownership;
use crate::support::ids;

#[laravel::input]
pub struct StoreAction {
    #[serde(rename = "type")]
    #[validate(required, one_of("webhook"))]
    kind: String,
    #[validate(required, max_length(255))]
    label: String,
    #[validate(max_length(100))]
    group: Option<String>,
    config: Option<Value>,
    fire_on_error: Sometimes<bool>,
    export_artifacts_screenshots: Sometimes<Option<bool>>,
    export_artifacts_downloads: Sometimes<Option<bool>>,
    export_artifacts_recording: Sometimes<Option<bool>>,
    scope: Sometimes<String>,
    team_id: Option<String>,
}

impl ValidatesRequest for StoreAction {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules, "scope").await
    }
}

#[laravel::input]
pub struct UpdateAction {
    #[validate(max_length(255))]
    label: Sometimes<String>,
    #[validate(max_length(100))]
    group: Sometimes<Option<String>>,
    config: Sometimes<Option<Value>>,
    is_active: Sometimes<bool>,
    fire_on_error: Sometimes<bool>,
    export_artifacts_screenshots: Sometimes<Option<bool>>,
    export_artifacts_downloads: Sometimes<Option<bool>>,
    export_artifacts_recording: Sometimes<Option<bool>>,
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateAction {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        scope_rule(rules, "scope").await
    }
}

#[laravel::input]
pub struct DestroyActions {
    #[validate(required, min_items(1), distinct)]
    ids: Vec<String>,
}

impl ValidatesRequest for DestroyActions {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let flow: Flow = request.model("flow").await?;

        Ok(rules.each_value(
            "ids",
            [Rule::exists(FlowAction::id).filter(FlowAction::flow_id.eq(flow.id))],
        ))
    }
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::update, &flow).await?;
    let input: StoreAction = request.validate().await?;

    let team_id = ownership::resolve_workspace_team_id(input.team_id.as_deref(), &flow.workspace_id).await?;
    let scope = input.scope.present().cloned().unwrap_or_else(|| "owner".to_owned());
    let team_id = if scope == "team" { team_id } else { None };
    assignment::ensure_owner_satisfies_scope(&flow.workspace_id, &user.id, &scope, team_id.as_deref()).await?;

    let mut action = FlowAction::create()
        .id(ids::generate(FlowAction::ID_PREFIX))
        .flow_id(flow.id.clone())
        .user_id(user.id.clone())
        .kind(input.kind)
        .label(input.label)
        .group(input.group)
        .config(input.config.filter(|config| !config.is_null()))
        .scope(scope)
        .team_id(team_id);
    if let Some(fire_on_error) = input.fire_on_error.present() {
        action = action.fire_on_error(*fire_on_error);
    }
    if let Some(value) = input.export_artifacts_screenshots.present() {
        action = action.export_artifacts_screenshots(*value);
    }
    if let Some(value) = input.export_artifacts_downloads.present() {
        action = action.export_artifacts_downloads(*value);
    }
    if let Some(value) = input.export_artifacts_recording.present() {
        action = action.export_artifacts_recording(*value);
    }
    action.await?;

    Ok(back_with_success("Action created."))
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut flow_action: FlowAction,
    request: Request,
) -> laravel::Result<Redirect> {
    let flow = parent_flow(&flow_action, &workspace.id).await?;
    user.authorize(FlowActionPolicy::update, &flow_action).await?;
    let input: UpdateAction = request.validate().await?;
    let workspace_id = flow.workspace_id.as_str();

    let team_id = match &input.team_id {
        Sometimes::Present(team_id) => {
            Sometimes::Present(ownership::resolve_workspace_team_id(team_id.as_deref(), workspace_id).await?)
        }
        Sometimes::Missing => Sometimes::Missing,
    };
    let scope_changed = input.scope.present().is_some_and(|scope| *scope != flow_action.scope);
    let team_changed = team_id.present().is_some_and(|team_id| *team_id != flow_action.team_id);
    if scope_changed || team_changed {
        user.authorize(FlowActionPolicy::manage_scope, &flow_action).await?;
    }

    let owner_id = match input.user_id.present().cloned().flatten() {
        Some(requested) => Some(
            ownership::resolve_owner_id(&user, workspace_id, &flow_action.user_id, Some(&requested), "user_id").await?,
        ),
        None => None,
    };
    let scope = input
        .scope
        .present()
        .cloned()
        .unwrap_or_else(|| flow_action.scope.clone());
    let team_id = if scope == "team" {
        team_id
            .present()
            .cloned()
            .flatten()
            .or_else(|| flow_action.team_id.clone())
    } else {
        None
    };
    let owner = owner_id.clone().unwrap_or_else(|| flow_action.user_id.clone());
    assignment::ensure_owner_satisfies_scope(workspace_id, &owner, &scope, team_id.as_deref()).await?;

    let mut update = flow_action.update().team_id(team_id);
    if let Some(label) = input.label.present() {
        update = update.label(label.clone());
    }
    if let Some(group) = input.group.present() {
        update = update.group(group.clone());
    }
    if let Some(config) = input.config.present() {
        update = update.config(config.clone().filter(|config| !config.is_null()));
    }
    if let Some(is_active) = input.is_active.present() {
        update = update.is_active(*is_active);
    }
    if let Some(fire_on_error) = input.fire_on_error.present() {
        update = update.fire_on_error(*fire_on_error);
    }
    if let Some(value) = input.export_artifacts_screenshots.present() {
        update = update.export_artifacts_screenshots(*value);
    }
    if let Some(value) = input.export_artifacts_downloads.present() {
        update = update.export_artifacts_downloads(*value);
    }
    if let Some(value) = input.export_artifacts_recording.present() {
        update = update.export_artifacts_recording(*value);
    }
    if let Some(scope) = input.scope.present() {
        update = update.scope(scope.clone());
    }
    if let Some(owner_id) = owner_id {
        update = update.user_id(owner_id);
    }
    update.await?;

    Ok(back_with_success("Action updated."))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow_action: FlowAction,
) -> laravel::Result<Redirect> {
    parent_flow(&flow_action, &workspace.id).await?;
    user.authorize(FlowActionPolicy::delete, &flow_action).await?;
    flow_action.delete().await?;

    Ok(back_with_success("Action deleted."))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    ensure_in_workspace(&flow, &workspace.id)?;
    user.authorize(FlowPolicy::update, &flow).await?;
    let input: DestroyActions = request.validate().await?;

    let actions = FlowAction::query()
        .filter(FlowAction::flow_id.eq(&flow.id))
        .filter(FlowAction::id.is_in(&input.ids))
        .order_by(FlowAction::id)
        .get()
        .await?;
    for action in &actions {
        user.authorize(FlowActionPolicy::delete, action).await?;
    }

    let count = actions.len();
    db::transaction_with_attempts(3, async |_| {
        for action in &actions {
            action.clone().delete().await?;
        }

        Ok(())
    })
    .await?;

    Ok(back_with_success(if count == 1 {
        "Action deleted.".to_owned()
    } else {
        format!("{count} actions deleted.")
    }))
}

async fn parent_flow(action: &FlowAction, workspace_id: &str) -> laravel::Result<Flow> {
    let flow = Flow::query()
        .filter(Flow::id.eq(&action.flow_id))
        .first_or_fail()
        .await?;
    ensure_in_workspace(&flow, workspace_id)?;

    Ok(flow)
}
