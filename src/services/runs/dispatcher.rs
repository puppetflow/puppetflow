use laravel::cache;
use laravel::db;
use laravel::model::create;
use laravel::prelude::*;
use serde_json::{Map, Value};

use crate::models::{Flow, FlowRun, FlowVersion, User, Workspace};
use crate::proprietary::policies::FlowPolicy;
use crate::proprietary::services::licensing::guard;
use crate::proprietary::services::runs::{ProductionRunDecision, production};
use crate::services::runs::jobs::RunFlowJob;
use crate::services::runs::proxy::{self, ProxyOverride};
use crate::services::runs::settings::EffectiveSettings;
use crate::services::runs::{bootstrapper, code, instrumenter, queue_router, terminalizer};
use crate::services::storage::paths;
use crate::services::variable::resolver;
use crate::support::coerce;
use crate::support::crypt::SafeEncrypted;

/// How a run is started; `Default` is a manual run of the flow's current code.
#[derive(Clone, Debug)]
pub struct DispatchOptions {
    pub input: Map<String, Value>,
    pub trigger_type: String,
    pub code_override: Option<String>,
    pub trigger_id: Option<String>,
    pub webhook_info: Option<Value>,
    /// Explicit per-run proxy; defaults to the trigger proxy when a trigger fires.
    pub proxy_override: Option<ProxyOverride>,
}

impl Default for DispatchOptions {
    fn default() -> Self {
        Self {
            input: Map::new(),
            trigger_type: "manual".to_owned(),
            code_override: None,
            trigger_id: None,
            webhook_info: None,
            proxy_override: None,
        }
    }
}

/// Creates a pending run of `flow` for `user` and queues it on its worker queue.
pub async fn dispatch(flow: &mut Flow, user: &User, options: DispatchOptions) -> laravel::Result<FlowRun> {
    guard::ensure("flow runner").await?;
    let workspace = Workspace::find(&flow.workspace_id).await?;
    let input = effective_input(flow, workspace.as_ref(), options.input);
    let trigger_type = options.trigger_type.as_str();

    if trigger_type == "manual" {
        user.authorize(FlowPolicy::execute, flow).await?;
    } else {
        user.authorize(FlowPolicy::execute_automated, flow).await?;
    }
    resolver::resolve(
        &Value::Object(input.clone()),
        Some(&user.id),
        &flow.workspace_id,
        None,
        false,
    )
    .await?;
    let trigger = bootstrapper::authorize_trigger_execution(options.trigger_id.as_deref(), user, flow).await?;
    let proxy_override = options
        .proxy_override
        .or_else(|| trigger.as_ref().and_then(ProxyOverride::from_trigger));

    let mut flow_version_id = None;
    // Repository flows keep the repository as their source of truth and are not versioned.
    let resolved_code =
        if trigger_type != "manual" && options.code_override.is_none() && flow.source_type != "repository" {
            let published_version = match flow.published_version_id {
                Some(version_id) => FlowVersion::find(version_id).await?,
                None => None,
            };
            let Some(published_version) = published_version else {
                return Err(laravel::abort_with(403, "This flow does not have a published version."));
            };
            flow_version_id = Some(published_version.id);
            published_version.code
        } else {
            code::resolve(flow, options.code_override.clone(), Some(user)).await?
        };
    if flow.source_type == "repository" && !resolved_code.as_deref().is_some_and(bootstrapper::php_truthy) {
        return Err(laravel::abort_with(
            403,
            "Repository flow source is not available to the current user.",
        ));
    }
    let code_to_run = instrumenter::instrument(resolved_code);
    *flow = Flow::find_or_fail(flow.id.clone()).await?;
    let decision = production::decide(flow, trigger_type);
    let proxy_snapshot = proxy::resolve(flow, user, proxy_override.as_ref()).await?;

    let mut run = create_pending_run(PendingRun {
        flow,
        user,
        input: Value::Object(input),
        trigger_type,
        code_to_run,
        trigger_id: options.trigger_id.as_deref(),
        webhook_info: options.webhook_info,
        decision: &decision,
        flow_version_id,
        proxy_snapshot,
    })
    .await?;

    terminalizer::update_flow_summary(flow, &run, None).await?;
    production::log_dispatch(flow, &run, &decision);
    let queue = queue_router::assign(&mut run, flow).await?;
    RunFlowJob::new(&run).await?.dispatch().on_queue(queue).await?;

    Ok(run)
}

struct PendingRun<'a> {
    flow: &'a Flow,
    user: &'a User,
    input: Value,
    trigger_type: &'a str,
    code_to_run: Option<String>,
    trigger_id: Option<&'a str>,
    webhook_info: Option<Value>,
    decision: &'a ProductionRunDecision,
    flow_version_id: Option<i64>,
    proxy_snapshot: Value,
}

async fn create_pending_run(pending: PendingRun<'_>) -> laravel::Result<FlowRun> {
    let PendingRun {
        flow,
        user,
        input,
        trigger_type,
        code_to_run,
        trigger_id,
        webhook_info,
        decision,
        flow_version_id,
        proxy_snapshot,
    } = pending;
    let proxy_snapshot = SafeEncrypted::new(proxy_snapshot)?;

    cache::lock(&paths::flow_lock_name(&flow.id), 300.seconds())?
        .block(30.seconds())
        .get(async || {
            db::transaction_with_attempts(3, async |_| {
                production::reserve(decision, trigger_type).await?;

                create!(FlowRun {
                    flow_id: &flow.id,
                    flow_version_id,
                    triggered_by: Some(user.id.clone()),
                    trigger_id: trigger_id.map(str::to_owned),
                    trigger_type: trigger_type.to_owned(),
                    status: "pending".to_owned(),
                    input: Some(input.clone()),
                    code_snapshot: code_to_run.clone(),
                    webhook_info: webhook_info.clone(),
                    resolved_secrets: None,
                    is_production: decision.is_production,
                    manual_run_score_audit: decision.initial_audit(),
                    proxy_snapshot: Some(proxy_snapshot.clone()),
                })
                .await
            })
            .await
        })
        .await
}

fn effective_input(flow: &Flow, workspace: Option<&Workspace>, input: Map<String, Value>) -> Map<String, Value> {
    let mut merged = match flow
        .default_inputs
        .as_ref()
        .filter(|defaults| coerce::is_array(defaults))
    {
        Some(defaults) => coerce::array_entries(defaults)
            .into_iter()
            .map(|(key, value)| (key, value.clone()))
            .collect::<Map<String, Value>>(),
        None => Map::new(),
    };
    merged.extend(input);

    let settings = EffectiveSettings::new(flow, workspace);
    let (viewport_width, viewport_height) = settings.viewport();
    let effective_keyboard_speed = settings.keyboard_speed() as f64;

    let keyboard_speed = match merged.get("$keyboardSpeed").filter(|value| !value.is_null()) {
        Some(raw) => php_float(raw)
            .filter(|speed| *speed >= 0.0)
            .unwrap_or(effective_keyboard_speed),
        None => effective_keyboard_speed,
    };
    let viewport_width = positive_int(merged.get("$viewportWidth")).unwrap_or(viewport_width);
    let viewport_height = positive_int(merged.get("$viewportHeight")).unwrap_or(viewport_height);

    merged.insert("$keyboardSpeed".to_owned(), Value::from(keyboard_speed));
    merged.insert("$viewportWidth".to_owned(), Value::from(viewport_width));
    merged.insert("$viewportHeight".to_owned(), Value::from(viewport_height));

    merged
}

fn positive_int(raw: Option<&Value>) -> Option<i64> {
    let raw = raw.filter(|value| !value.is_null())?;

    php_float(raw)
        .map(|value| value.trunc() as i64)
        .filter(|value| *value > 0)
}

/// The value of a PHP numeric (number or numeric string), `None` for anything else.
fn php_float(value: &Value) -> Option<f64> {
    if !coerce::is_numeric(value) {
        return None;
    }

    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    }
}
