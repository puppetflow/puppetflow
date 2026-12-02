// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::db;
use laravel::time::Timestamp;

use crate::http::errors::RunQuotaExceeded;
use crate::models::{Flow, FlowRun};
use crate::proprietary::services::feature_flags::cycle;
use crate::proprietary::services::runs::ProductionRunDecision;
use crate::proprietary::services::runs::scoring;

pub fn decide(flow: &Flow, trigger_type: &str) -> ProductionRunDecision {
    let is_manual = trigger_type == "manual";
    let production_mode = if is_manual {
        flow.manual_run_production_mode
    } else {
        true
    };
    let reasons = if !is_manual {
        vec!["automated_trigger"]
    } else if flow.is_published {
        vec!["published_flow"]
    } else if production_mode {
        vec!["manual_production_usage"]
    } else {
        vec!["manual_development_usage"]
    };

    ProductionRunDecision {
        is_production: true,
        score: i64::from(flow.manual_run_score),
        production_mode,
        ruleset: scoring::RULESET_VERSION,
        reasons,
        is_manual,
    }
}

/// Reserves one production run of the cycle, failing with [`RunQuotaExceeded`] when it is used up.
pub async fn reserve(decision: &ProductionRunDecision, trigger_type: &str) -> laravel::Result<()> {
    if !decision.is_production {
        return Ok(());
    }

    let Some(cycle) = cycle::reserve().await? else {
        return Ok(());
    };
    if cycle.reserved {
        tracing::info!(
            trigger_type,
            used = cycle.used,
            limit = ?cycle.limit,
            "production_run_reserved"
        );

        return Ok(());
    }

    let resets_at = cycle
        .ends_at
        .parse::<Timestamp>()
        .map(|ends_at| ends_at.strftime("%a, %b %-d, %Y %-I:%M %p").to_string())
        .unwrap_or_else(|_| cycle.ends_at.clone());
    tracing::warn!(
        trigger_type,
        used = cycle.used,
        limit = ?cycle.limit,
        resets_at = %cycle.ends_at,
        "production_run_reservation_denied"
    );
    let limit = cycle.limit.map(|limit| limit.to_string()).unwrap_or_default();

    Err(RunQuotaExceeded(format!(
        "Run quota reached for the current subscription cycle ({}/{limit} runs). {trigger_type} runs resume on {resets_at}.",
        cycle.used
    ))
    .into())
}

pub fn log_dispatch(flow: &Flow, run: &FlowRun, decision: &ProductionRunDecision) {
    if !decision.is_manual || !decision.is_production {
        return;
    }

    tracing::info!(
        workspace_id = %flow.workspace_id,
        flow_id = %flow.id,
        run_id = run.id,
        score = decision.score,
        threshold = scoring::ENTER_PRODUCTION_SCORE,
        ruleset = decision.ruleset,
        reasons = ?decision.reasons,
        "manual_run_classified_as_production"
    );
}

/// Finalizes production usage and scores a run that the caller holds locked. The audit is
/// copied onto `mirror` when given.
pub async fn handle_locked_terminal_run(persisted: &FlowRun, mirror: Option<&mut FlowRun>) -> laravel::Result<()> {
    if cycle::release_cancelled_run(persisted).await? {
        tracing::info!(
            flow_id = %persisted.flow_id,
            run_id = persisted.id,
            "cancelled_production_run_released"
        );
    }

    match scoring::score_terminal_run(persisted).await {
        Ok(Some(audit)) => {
            if let Some(mirror) = mirror {
                mirror.manual_run_score_audit = Some(audit).into();
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!(
            flow_id = %persisted.flow_id,
            run_id = persisted.id,
            trigger_type = %persisted.trigger_type,
            error = %error,
            fail_open = true,
            "manual_run_scoring_failed"
        ),
    }

    Ok(())
}

/// Locks and handles a terminal run on its own.
pub async fn handle_terminal_run(run: &mut FlowRun) {
    let run_id = run.id;
    let result = db::transaction_with_attempts(3, async |_| {
        let Some(persisted) = FlowRun::query()
            .filter(FlowRun::id.eq(run_id))
            .lock_for_update()
            .first()
            .await?
        else {
            return Ok(None);
        };
        let mut mirror = run.clone();
        handle_locked_terminal_run(&persisted, Some(&mut mirror)).await?;

        Ok(Some(mirror.manual_run_score_audit))
    })
    .await;

    match result {
        Ok(Some(audit)) => run.manual_run_score_audit = audit,
        Ok(None) => {}
        Err(error) => tracing::warn!(
            flow_id = %run.flow_id,
            run_id = run.id,
            trigger_type = %run.trigger_type,
            error = %error,
            "production_run_terminal_handling_failed"
        ),
    }
}
