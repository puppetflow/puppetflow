use std::collections::HashMap;

use laravel::db::{self, Condition};
use laravel::inertia::{self, Page, props};
use serde_json::{Value, json};

use crate::http::CurrentContext;
use crate::models::{Flow, FlowAction, FlowRun, FlowTrigger, User};
use crate::proprietary::authorization::visibility;
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::services::feature_flags::cycle;
use crate::services::explorer::ownership;
use crate::services::flow::serialization;
use crate::services::runs::serialization::{Projection, RUN_COLUMNS, client_runs};
use crate::services::storage::uploads;

const RUN_VISIBLE: &[&str] = &["console_logs", "action_logs", "code_snapshot"];

pub async fn show(context: CurrentContext) -> laravel::Result<Page> {
    let workspace_id = context.workspace.id.clone();
    let flows = visibility::flows(&context.authorization);
    let runs = visibility::flow_runs(&context.authorization).await?;

    let total_flows = Flow::query().filter(flows.clone()).count().await?;
    let published_flows = Flow::query()
        .filter(flows.clone())
        .filter(Flow::is_published.eq(true))
        .count()
        .await?;

    let recent_runs = FlowRun::query()
        .filter(runs.clone())
        .latest(FlowRun::created_at)
        .limit(10)
        .get()
        .await?;

    let total_runs = FlowRun::query().filter(runs.clone()).count().await?;
    let failed_runs = count_runs(&runs, "error").await?;
    let pending_runs = count_runs(&runs, "pending").await?;
    let running_count = count_runs(&runs, "running").await?;
    let operator_seconds_saved: i64 = FlowRun::query()
        .filter(runs.clone())
        .filter(FlowRun::status.eq("success"))
        .sum(db::raw!(
            "(SELECT flows.operator_seconds FROM flows WHERE flows.id = flow_runs.flow_id)"
        ))
        .await?
        .unwrap_or_default();

    let running_runs = FlowRun::query()
        .filter(runs)
        .filter(FlowRun::status.is_in(["running", "pending"]))
        .latest(FlowRun::created_at)
        .get()
        .await?;

    Ok(inertia::render(
        "Dashboard/Dashboard",
        props! {
            stats => json!({
                "totalFlows": total_flows,
                "publishedFlows": published_flows,
                "totalRuns": total_runs,
                "failedRuns": failed_runs,
                "pendingRuns": pending_runs,
                "runningRuns": running_count,
                "operatorSecondsSaved": operator_seconds_saved,
                "cycle": cycle::current().await?,
            }),
            recentRuns => dashboard_runs(&recent_runs).await?,
            runningRuns => dashboard_runs(&running_runs).await?,
            recentFlows => inertia::lazy(async move || recent_flows(flows.clone(), &workspace_id).await),
        },
    ))
}

async fn count_runs(runs: &Condition, status: &str) -> laravel::Result<u64> {
    FlowRun::query()
        .filter(runs.clone())
        .filter(FlowRun::status.eq(status))
        .count()
        .await
}

/// Runs with their secrets redacted, the logs and code made visible, and a summary of their flow.
async fn dashboard_runs(runs: &[FlowRun]) -> laravel::Result<Vec<Value>> {
    let mut flow_ids: Vec<&str> = runs.iter().map(|run| run.flow_id.as_str()).collect();
    flow_ids.sort_unstable();
    flow_ids.dedup();
    let flows: HashMap<String, Flow> = if flow_ids.is_empty() {
        HashMap::new()
    } else {
        Flow::query()
            .filter(Flow::id.is_in(flow_ids))
            .get()
            .await?
            .into_iter()
            .map(|flow| (flow.id.clone(), flow))
            .collect()
    };

    let mut serialized = client_runs(runs, Projection::list(RUN_COLUMNS).visible(RUN_VISIBLE)).await?;
    for (run, value) in runs.iter().zip(serialized.iter_mut()) {
        if let Value::Object(attributes) = value {
            attributes.shift_remove("trigger");
            attributes.insert("flow".to_owned(), flows.get(&run.flow_id).map_or(Value::Null, run_flow));
        }
    }

    Ok(serialized)
}

/// The flow columns a run summary loads, with the attributes every flow appends.
fn run_flow(flow: &Flow) -> Value {
    let icon_url = flow
        .icon_upload_path
        .as_deref()
        .filter(|path| !path.is_empty() && flow.icon_type == "upload")
        .and_then(|path| uploads::url(path, Some(0)).ok());

    json!({
        "id": flow.id,
        "name": flow.name,
        "icon_type": flow.icon_type,
        "icon_value": flow.icon_value,
        "icon_color": flow.icon_color,
        "icon_upload_path": flow.icon_upload_path,
        "timeout_seconds": flow.timeout_seconds,
        "flow_type": flow.flow_type,
        "nodal_graph": flow.nodal_graph,
        "finally_enabled": flow.finally_enabled,
        "keyboard_speed": flow.keyboard_speed,
        "viewport_width": flow.viewport_width,
        "viewport_height": flow.viewport_height,
        "icon_url": icon_url,
        "library_locked": false,
    })
}

async fn recent_flows(flows: Condition, workspace_id: &str) -> laravel::Result<Vec<Value>> {
    let recent = Flow::query()
        .filter(flows)
        .latest(Flow::updated_at)
        .limit(5)
        .get()
        .await?;

    let owner_ids: Vec<String> = recent.iter().map(|flow| flow.owner_id.clone()).collect();
    let owners: HashMap<String, User> = if owner_ids.is_empty() {
        HashMap::new()
    } else {
        User::query()
            .filter(User::id.is_in(owner_ids.clone()))
            .get()
            .await?
            .into_iter()
            .map(|user| (user.id.clone(), user))
            .collect()
    };
    let team_ids: Vec<String> = recent.iter().filter_map(|flow| flow.team_id.clone()).collect();
    let teams: Vec<String> = if team_ids.is_empty() {
        Vec::new()
    } else {
        WorkspaceTeam::query()
            .filter(WorkspaceTeam::id.is_in(team_ids))
            .pluck(WorkspaceTeam::id)
            .await?
    };
    let has_owners = owner_ids.iter().any(|id| !id.is_empty());
    let roles = ownership::owner_workspace_roles(workspace_id, owner_ids).await?;

    let mut serialized = Vec::with_capacity(recent.len());
    for flow in &recent {
        let mut attributes = serialization::flow(flow);
        attributes.insert(
            "owner".to_owned(),
            owners.get(&flow.owner_id).map_or(
                Value::Null,
                |owner| json!({ "id": owner.id, "name": owner.name, "icon_url": null }),
            ),
        );
        attributes.insert(
            "team".to_owned(),
            flow.team_id
                .as_ref()
                .filter(|team_id| teams.contains(team_id))
                .map_or(Value::Null, |team_id| json!({ "id": team_id })),
        );
        serialization::insert_flow_attribute(
            &mut attributes,
            "triggers_count",
            json!(
                FlowTrigger::query()
                    .filter(FlowTrigger::flow_id.eq(&flow.id))
                    .count()
                    .await?
            ),
        );
        serialization::insert_flow_attribute(
            &mut attributes,
            "actions_count",
            json!(
                FlowAction::query()
                    .filter(FlowAction::flow_id.eq(&flow.id))
                    .count()
                    .await?
            ),
        );
        if has_owners {
            serialization::insert_flow_attribute(
                &mut attributes,
                "owner_workspace_role",
                json!(ownership::role_of(&roles, Some(flow.owner_id.as_str()))),
            );
        }
        serialized.push(Value::Object(attributes));
    }

    Ok(serialized)
}
