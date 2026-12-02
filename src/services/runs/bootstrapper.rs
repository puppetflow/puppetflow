use indexmap::IndexMap;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::http::errors::RunUnauthorized;
use crate::models::{Flow, FlowRun, FlowTrigger, FlowVersion, User};
use crate::proprietary::policies::{FlowPolicy, FlowTriggerPolicy};
use crate::services::flow::input_resource_resolver;
use crate::services::runs::{code, instrumenter, secrets};
use crate::services::variable::resolver::{self, VarsEnvEntry};

/// Authorizes a run against its flow, user and trigger, resolves its input and freezes its code.
pub async fn bootstrap(run: &mut FlowRun) -> laravel::Result<(Flow, Value, IndexMap<String, VarsEnvEntry>)> {
    let (flow, user) = authorize_run(run).await?;
    authorize_trigger_execution(run.trigger_id.as_deref(), &user, &flow).await?;

    let mut resolved_secrets = Vec::new();
    let input = input_resource_resolver::resolve(run.input.as_ref().unwrap_or(&json!([])));
    let resolved_input = resolver::resolve(
        &input,
        Some(&user.id),
        &flow.workspace_id,
        Some(&mut resolved_secrets),
        false,
    )
    .await?;
    let resolved_secrets = (!resolved_secrets.is_empty()).then(|| secrets::unique(resolved_secrets));
    secrets::replace(run, resolved_secrets).await?;

    refresh_code_snapshot(run, &flow, &user).await?;

    let vars_env = match resolver::build_vars_env(Some(&user.id), &flow.workspace_id, false).await {
        Ok(vars_env) => vars_env,
        Err(_) => {
            tracing::warn!(run_id = run.id, "Failed to build vars env.");
            IndexMap::new()
        }
    };

    Ok((flow, resolved_input, vars_env))
}

async fn authorize_run(run: &FlowRun) -> laravel::Result<(Flow, User)> {
    let Some(flow) = Flow::find(&run.flow_id).await? else {
        return Err(RunUnauthorized::error("The flow for this run no longer exists."));
    };

    let user = match &run.triggered_by {
        Some(user_id) if !user_id.is_empty() => User::find(user_id.clone()).await?,
        _ => None,
    };
    let Some(user) = user else {
        return Err(RunUnauthorized::error(
            "The user who triggered this run no longer exists.",
        ));
    };

    authorize_execution(&user, &flow, &run.trigger_type).await?;

    Ok((flow, user))
}

/// Authorizes `user` to execute `flow`, with the automated ability for anything but manual runs.
pub async fn authorize_execution(user: &User, flow: &Flow, trigger_type: &str) -> laravel::Result<()> {
    let manual = trigger_type == "manual";
    let allowed = if manual {
        user.can(FlowPolicy::execute, flow).await?
    } else {
        user.can(FlowPolicy::execute_automated, flow).await?
    };
    if allowed {
        return Ok(());
    }

    let denial = if manual {
        user.authorize(FlowPolicy::execute, flow).await
    } else {
        user.authorize(FlowPolicy::execute_automated, flow).await
    };
    Err(RunUnauthorized::denied(denial))
}

/// The active trigger `trigger_id` of `flow`, when its owner `user` may still use it.
pub async fn authorize_trigger_execution(
    trigger_id: Option<&str>,
    user: &User,
    flow: &Flow,
) -> laravel::Result<Option<FlowTrigger>> {
    let Some(trigger_id) = trigger_id else {
        return Ok(None);
    };

    let trigger = FlowTrigger::query()
        .filter(FlowTrigger::id.eq(trigger_id))
        .filter(FlowTrigger::flow_id.eq(flow.id.as_str()))
        .filter(FlowTrigger::is_active.eq(true))
        .first()
        .await?;
    let Some(trigger) = trigger.filter(|trigger| trigger.user_id == user.id) else {
        return Err(RunUnauthorized::error(
            "The trigger is no longer available to its owner.",
        ));
    };

    if !user.can(FlowTriggerPolicy::r#use, &trigger).await? {
        return Err(RunUnauthorized::denied(
            user.authorize(FlowTriggerPolicy::r#use, &trigger).await,
        ));
    }

    Ok(Some(trigger))
}

async fn refresh_code_snapshot(run: &mut FlowRun, flow: &Flow, user: &User) -> laravel::Result<()> {
    if run.code_snapshot.as_deref().is_some_and(php_truthy) {
        return Ok(());
    }

    let published_version = match run.flow_version_id {
        Some(version_id) => FlowVersion::find(version_id).await?,
        None => None,
    };
    let code = match published_version {
        Some(version) => version.code,
        None => code::resolve(flow, None, Some(user)).await?,
    };
    if let Some(code) = code.filter(|code| php_truthy(code)) {
        let snapshot = instrumenter::instrument(Some(code));
        FlowRun::query()
            .filter(FlowRun::id.eq(run.id))
            .update()
            .code_snapshot(snapshot.clone())
            .updated_at(Some(laravel::now().timestamp()))
            .await?;
        run.code_snapshot = snapshot;

        return Ok(());
    }
    if flow.source_type == "repository" {
        return Err(RunUnauthorized::error("Repository flow source is no longer available."));
    }

    Ok(())
}

pub fn php_truthy(value: &str) -> bool {
    !value.is_empty() && value != "0"
}
