// Explicit proprietary scope: the paid shared trigger scopes in this file implement paid Puppetflow
// features and are licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes, ValidatesRequest};
use serde_json::Value;

use crate::http::{CurrentContext, back_with_success};
use crate::models::{Flow, FlowTrigger, User};
use crate::proprietary::authorization::assignment;
use crate::proprietary::policies::{FlowPolicy, FlowTriggerPolicy};
use crate::rules::{AllowedScope, DistinctItem, ExistsUnderRoute, PhpArray, PhpBoolean, PhpString, php_bool};
use crate::services::explorer::ownership;
use crate::services::workspace::proxy_access;
use crate::support::json_column::{self, JsonText};
use crate::support::{coerce, ids};

#[laravel::input]
pub struct StoreTrigger {
    #[validate(required, one_of("webhook", "cron"))]
    r#type: String,
    #[validate(required, max_length(255))]
    label: String,
    #[validate(max_length(100))]
    group: Option<String>,
    #[validate(PhpArray)]
    input_template: Option<Value>,
    #[validate(PhpArray)]
    config: Option<Value>,
    #[validate(one_of("none", "auto", "specific"))]
    proxy_mode: Option<String>,
    #[validate(required_if(proxy_mode, "specific"))]
    workspace_proxy_id: Option<i64>,
    #[validate(AllowedScope::owner())]
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for StoreTrigger {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

#[laravel::input]
pub struct UpdateTrigger {
    #[validate(PhpString, max_length(255))]
    label: Sometimes<String>,
    #[validate(max_length(100))]
    group: Sometimes<Option<String>>,
    #[validate(PhpArray)]
    input_template: Sometimes<Option<Value>>,
    #[validate(PhpArray)]
    config: Sometimes<Option<Value>>,
    #[validate(one_of("none", "auto", "specific"))]
    proxy_mode: Sometimes<Option<String>>,
    #[validate(required_if(proxy_mode, "specific"))]
    workspace_proxy_id: Sometimes<Option<i64>>,
    #[validate(PhpBoolean)]
    is_active: Sometimes<Value>,
    #[validate(AllowedScope::owner())]
    scope: Sometimes<String>,
    team_id: Sometimes<Option<String>>,
    #[validate(exists(User::id))]
    user_id: Sometimes<Option<String>>,
}

impl ValidatesRequest for UpdateTrigger {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }
}

#[laravel::input]
#[validate(authenticated)]
pub struct DestroyTriggers {
    #[validate(required, min_items(1), each(DistinctItem, ExistsUnderRoute::flow("flow_triggers")))]
    ids: Vec<String>,
}

pub async fn store(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    request: Request,
) -> laravel::Result<Redirect> {
    laravel::abort_if(flow.workspace_id != workspace.id, 404)?;
    user.authorize(FlowPolicy::update, &flow).await?;

    let input: StoreTrigger = request.validate().await?;
    ensure_array("input_template", input.input_template.as_ref())?;
    ensure_array("config", input.config.as_ref())?;
    let team_id = match &input.team_id {
        Sometimes::Present(team_id) => {
            ownership::resolve_workspace_team_id(team_id.as_deref(), &flow.workspace_id).await?
        }
        Sometimes::Missing => None,
    };

    let scope = input.scope.present().cloned().unwrap_or_else(|| "owner".to_owned());
    let team_id = if scope == "team" { team_id } else { None };
    assignment::ensure_owner_satisfies_scope(&flow.workspace_id, &user.id, &scope, team_id.as_deref()).await?;
    let (proxy_mode, workspace_proxy_id) =
        normalize_proxy_override(input.proxy_mode, input.workspace_proxy_id, &flow, &user).await?;

    let token = (input.r#type == "webhook").then(|| laravel::str::random(48));
    create!(FlowTrigger {
        id: ids::generate(FlowTrigger::ID_PREFIX),
        flow_id: &flow.id,
        user_id: &user.id,
        kind: input.r#type,
        label: input.label,
        group: input.group,
        input_template: input.input_template,
        config: input.config,
        proxy_mode: proxy_mode,
        workspace_proxy_id: workspace_proxy_id,
        scope: scope,
        team_id: team_id,
        token: token,
    })
    .await?;

    Ok(back_with_success("Trigger created."))
}

pub async fn update(
    CurrentContext { user, workspace, .. }: CurrentContext,
    mut trigger: FlowTrigger,
    request: Request,
) -> laravel::Result<Redirect> {
    let flow = parent_flow(&trigger, &workspace.id).await?;
    user.authorize(FlowTriggerPolicy::update, &trigger).await?;

    let input: UpdateTrigger = request.validate().await?;
    if let Sometimes::Present(template) = &input.input_template {
        ensure_array("input_template", template.as_ref())?;
    }
    if let Sometimes::Present(config) = &input.config {
        ensure_array("config", config.as_ref())?;
    }

    let workspace_id = flow.workspace_id.clone();
    let requested_team_id = match input.team_id.present() {
        Some(team_id) => Some(ownership::resolve_workspace_team_id(team_id.as_deref(), &workspace_id).await?),
        None => None,
    };
    let requested_scope = input.scope.present().cloned();
    let scope_changed = requested_scope.as_ref().is_some_and(|scope| *scope != trigger.scope);
    let team_changed = requested_team_id
        .as_ref()
        .is_some_and(|team_id| *team_id != trigger.team_id);
    if scope_changed || team_changed {
        user.authorize(FlowTriggerPolicy::manage_scope, &trigger).await?;
    }

    let owner_id = ownership::resolve_owner_id(
        &user,
        &workspace_id,
        &trigger.user_id,
        input.user_id.present().and_then(Option::as_deref),
        "user_id",
    )
    .await?;
    let scope = requested_scope.clone().unwrap_or_else(|| trigger.scope.clone());
    let team_id = if scope == "team" {
        requested_team_id.unwrap_or_else(|| trigger.team_id.clone())
    } else {
        None
    };
    assignment::ensure_owner_satisfies_scope(&workspace_id, &owner_id, &scope, team_id.as_deref()).await?;

    let proxy = match input.proxy_mode {
        Sometimes::Present(mode) => {
            // The trigger owner is the user the run executes as, so the proxy must be visible to them.
            let owner = User::find(owner_id.clone())
                .await?
                .ok_or_else(|| laravel::abort_with(422, "The trigger owner could not be resolved."))?;
            let proxy_id = input.workspace_proxy_id.present().copied().flatten();
            Some(normalize_proxy_override(mode, proxy_id, &flow, &owner).await?)
        }
        Sometimes::Missing => None,
    };

    json_column::update(&mut trigger, |trigger| {
        if let Sometimes::Present(label) = input.label {
            trigger.label = label;
        }
        if let Sometimes::Present(group) = input.group {
            trigger.group = group;
        }
        if let Sometimes::Present(input_template) = input.input_template {
            trigger.input_template = JsonText(input_template);
        }
        if let Sometimes::Present(config) = input.config {
            trigger.config = JsonText(config);
        }
        match proxy {
            Some((proxy_mode, workspace_proxy_id)) => {
                trigger.proxy_mode = proxy_mode;
                trigger.workspace_proxy_id = workspace_proxy_id;
            }
            None => {
                if let Sometimes::Present(workspace_proxy_id) = input.workspace_proxy_id {
                    trigger.workspace_proxy_id = workspace_proxy_id;
                }
            }
        }
        if let Sometimes::Present(is_active) = &input.is_active {
            trigger.is_active = php_bool(is_active);
        }
        if let Some(scope) = requested_scope {
            trigger.scope = scope;
        }
        trigger.team_id = team_id;
        if let Sometimes::Present(Some(_)) = input.user_id {
            trigger.user_id = owner_id;
        }
    })
    .await?;

    Ok(back_with_success("Trigger updated."))
}

pub async fn destroy(
    CurrentContext { user, workspace, .. }: CurrentContext,
    trigger: FlowTrigger,
) -> laravel::Result<Redirect> {
    parent_flow(&trigger, &workspace.id).await?;
    user.authorize(FlowTriggerPolicy::delete, &trigger).await?;

    trigger.delete().await?;

    Ok(back_with_success("Trigger deleted."))
}

pub async fn destroy_batch(
    CurrentContext { user, workspace, .. }: CurrentContext,
    flow: Flow,
    Valid(input): Valid<DestroyTriggers>,
) -> laravel::Result<Redirect> {
    laravel::abort_if(flow.workspace_id != workspace.id, 404)?;
    user.authorize(FlowPolicy::update, &flow).await?;

    let triggers = FlowTrigger::query()
        .filter(FlowTrigger::flow_id.eq(&flow.id))
        .filter(FlowTrigger::id.is_in(input.ids.clone()))
        .order_by(FlowTrigger::id.asc())
        .get()
        .await?;
    let mut errors = InvalidInput::new();
    for (index, id) in input.ids.iter().enumerate() {
        if !triggers.iter().any(|trigger| trigger.id == *id) {
            errors = errors.with(format!("ids.{index}"), format!("The selected ids.{index} is invalid."));
        }
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }

    for trigger in &triggers {
        user.authorize(FlowTriggerPolicy::delete, trigger).await?;
    }

    let count = triggers.len();
    db::transaction_with_attempts(3, async |_| {
        for trigger in &triggers {
            FlowTrigger::query()
                .filter(FlowTrigger::id.eq(&trigger.id))
                .delete()
                .await?;
        }
        Ok(())
    })
    .await?;

    Ok(back_with_success(if count == 1 {
        "Trigger deleted.".to_owned()
    } else {
        format!("{count} triggers deleted.")
    }))
}

/// Clears the proxy id unless a specific proxy is requested, and checks that proxy is usable by the owner.
async fn normalize_proxy_override(
    mode: Option<String>,
    workspace_proxy_id: Option<i64>,
    flow: &Flow,
    owner: &User,
) -> laravel::Result<(Option<String>, Option<i64>)> {
    match mode.as_deref() {
        None => Ok((None, None)),
        Some("specific") => {
            proxy_access::ensure_usable(workspace_proxy_id, &flow.workspace_id, owner, "workspace_proxy_id").await?;
            Ok((mode, workspace_proxy_id))
        }
        Some(_) => Ok((mode, None)),
    }
}

async fn parent_flow(trigger: &FlowTrigger, workspace_id: &str) -> laravel::Result<Flow> {
    let flow = Flow::find(trigger.flow_id.clone())
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    laravel::abort_if(flow.workspace_id != workspace_id, 404)?;

    Ok(flow)
}

/// Laravel's `array` rule, for fields that accept both lists and maps.
fn ensure_array(key: &str, value: Option<&Value>) -> laravel::Result<()> {
    match value {
        Some(value) if !value.is_null() && !coerce::is_array(value) => Err(InvalidInput::new()
            .with(key, format!("The {} field must be an array.", key.replace('_', " ")))
            .into()),
        _ => Ok(()),
    }
}
