use crate::models::{Flow, FlowRun, Workspace};
use crate::services::runs::cleanup;
use crate::services::runs::settings::EffectiveSettings;

/// Deletes the oldest stopped runs of the flow beyond its retention limit. Failures are logged.
pub async fn enforce(flow: &Flow) {
    if let Err(error) = enforce_limit(flow).await {
        tracing::warn!("Retention cleanup failed for flow {}: {error}", flow.id);
    }
}

async fn enforce_limit(flow: &Flow) -> laravel::Result<()> {
    let workspace = Workspace::find(&flow.workspace_id).await?;
    let limit = EffectiveSettings::new(flow, workspace.as_ref())
        .retention_limit()
        .await?;
    if limit <= 0 {
        return Ok(());
    }

    let completed_runs = || {
        FlowRun::query()
            .filter(FlowRun::flow_id.eq(&flow.id))
            .filter(!FlowRun::status.is_in(["pending", "running"]))
    };
    let total_runs = completed_runs().count().await? as i64;
    if total_runs <= limit {
        return Ok(());
    }

    let runs_to_delete = completed_runs()
        .order_by(FlowRun::created_at.desc())
        .offset(limit as u64)
        .limit((total_runs - limit) as u64)
        .get()
        .await?;

    cleanup::delete_runs(&runs_to_delete).await?;
    if !runs_to_delete.is_empty() {
        tracing::info!(
            "Retention cleanup: deleted {} run(s) for flow \"{}\" (limit: {limit})",
            runs_to_delete.len(),
            flow.name
        );
    }

    Ok(())
}
