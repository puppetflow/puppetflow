use laravel::auth::Authorizable;
use laravel::validation::InvalidInput;

use super::arguments::{self, McpArguments};
use super::context::McpToolContext;
use crate::models::{Flow, FlowRun};
use crate::policies::{Ability, FlowRunPolicy};
use crate::proprietary::models::WorkspaceTeam;
use crate::proprietary::policies::FlowPolicy;

/// A flow of the workspace the user may view, by ID. Flows not exposed to MCP are refused unless
/// `require_exposed` is false.
pub async fn flow(identifier: &str, context: &McpToolContext, require_exposed: bool) -> laravel::Result<Flow> {
    if identifier.is_empty() {
        return Err(invalid("flow_id", "Flow ID is required."));
    }

    let flow = Flow::first_where(Flow::workspace_id.eq(&context.workspace.id) & Flow::id.eq(identifier)).await?;
    let Some(flow) = flow else {
        return Err(invalid("flow_id", "Flow not found."));
    };
    if !context.user.can(FlowPolicy::view, &flow).await? {
        return Err(invalid("flow_id", "Flow not found."));
    }
    if require_exposed && !flow.available_in_mcp {
        return Err(invalid("flow_id", "Flow is not available in MCP."));
    }

    Ok(flow)
}

/// The ID of a team of the workspace.
pub async fn team(identifier: &str, context: &McpToolContext) -> laravel::Result<String> {
    let team = WorkspaceTeam::first_where(
        WorkspaceTeam::workspace_id.eq(&context.workspace.id) & WorkspaceTeam::id.eq(identifier),
    )
    .await?;

    team.map(|team| team.id)
        .ok_or_else(|| invalid("team_id", "The selected team is invalid."))
}

/// The exposed flow named by `flow_id` and its run named by `run_id`, when the user holds the
/// run ability (`View`, `ContinueRun`, `KillRun` or `Delete`).
pub async fn run(
    arguments: &McpArguments,
    context: &McpToolContext,
    ability: Ability,
) -> laravel::Result<(Flow, FlowRun)> {
    let flow = flow(arguments::string(arguments, "flow_id", "").trim(), context, true).await?;
    let run_id = arguments::integer(arguments, "run_id", 0);
    if run_id <= 0 {
        return Err(invalid("run_id", "Run ID is required."));
    }

    let run = FlowRun::first_where(FlowRun::flow_id.eq(&flow.id) & FlowRun::id.eq(run_id)).await?;
    let Some(run) = run else {
        return Err(invalid("run_id", "Run not found."));
    };
    let user = &context.user;
    let allowed = match ability {
        Ability::View => user.can(FlowRunPolicy::view, &run).await?,
        Ability::ContinueRun => user.can(FlowRunPolicy::continue_run, &run).await?,
        Ability::KillRun => user.can(FlowRunPolicy::kill_run, &run).await?,
        Ability::Delete => user.can(FlowRunPolicy::delete, &run).await?,
        _ => false,
    };
    if !allowed {
        return Err(invalid("run_id", "Run not found."));
    }

    Ok((flow, run))
}

/// A tool argument error, reported to the client as the tool's error text.
pub fn invalid(field: &str, message: &str) -> laravel::Error {
    InvalidInput::new().with(field, message).into()
}
