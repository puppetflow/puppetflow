use laravel::prelude::*;
use laravel::queue::{Attempt, Queueable, job};
use laravel::task;

use crate::http::errors::{RunQuotaExceeded, UnresolvedVariable};
use crate::models::{Flow, FlowRun};
use crate::proprietary::services::licensing::LicenseRuntimeLocked;
use crate::services::runs::{processor, settings, terminalizer};

/// Executes one run on the worker queue it was assigned to.
///
/// Retries and the time limit depend on the flow, so the type-level options are only upper bounds:
/// `tries` and `timeout_seconds` are fixed at dispatch and enforced in `handle`.
#[derive(Queueable)]
pub struct RunFlowJob {
    pub run: FlowRun,
    pub tries: u32,
    pub timeout_seconds: i64,
}

impl RunFlowJob {
    pub async fn new(run: &FlowRun) -> laravel::Result<Self> {
        let Some(flow) = Flow::find(&run.flow_id).await? else {
            return Err(laravel::Error::msg("Flow run is missing its flow."));
        };

        Ok(Self {
            run: run.clone(),
            tries: u32::try_from(settings::max_retries(&flow).await? + 1).unwrap_or(u32::MAX),
            timeout_seconds: settings::timeout_seconds(&flow).await? + 30,
        })
    }
}

#[job(name = "runs.run_flow", tries = 1000, timeout = 10_000_029.seconds())]
impl RunFlowJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let mut run = self.run;
        let timeout = self.timeout_seconds.max(1);

        let outcome = match task::timeout(timeout.seconds(), process(&mut run)).await {
            Ok(outcome) => outcome,
            Err(timed_out) => {
                fail_stopped_worker(&mut run).await;
                Err(timed_out.into())
            }
        };

        match outcome {
            Ok(()) => Ok(()),
            Err(error) if is_unrecoverable(&error) => {
                terminalizer::fail_queued_run(&mut run, Some(&error)).await?;
                attempt.delete();
                Ok(())
            }
            Err(error) if attempt.number() >= self.tries => {
                attempt.fail(error);
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let mut run = self.run;
        terminalizer::fail_queued_run(&mut run, Some(error)).await?;

        Ok(())
    }
}

async fn process(run: &mut FlowRun) -> laravel::Result<()> {
    processor::process(run).await?;

    let persisted_status: Option<String> = FlowRun::query()
        .filter(FlowRun::id.eq(run.id))
        .value(FlowRun::status)
        .await?;
    if persisted_status.as_deref() == Some("running") {
        terminalizer::fail_interrupted_run(run, "Run processing returned without reporting a terminal status.").await?;
    }

    Ok(())
}

/// A run left running when its attempt is cancelled must not stay "running" forever.
async fn fail_stopped_worker(run: &mut FlowRun) {
    let Ok(Some(fresh)) = FlowRun::find(run.id).await else {
        return;
    };
    *run = fresh;
    if run.status != "running" {
        return;
    }

    match terminalizer::fail_interrupted_run(run, "Run worker stopped before reporting a terminal status.").await {
        Ok(true) => tracing::error!(
            flow_id = %run.flow_id,
            run_id = run.id,
            "Flow run terminalized by worker shutdown guard."
        ),
        Ok(false) => {}
        Err(error) => laravel::report(error),
    }
}

fn is_unrecoverable(error: &laravel::Error) -> bool {
    error.is::<LicenseRuntimeLocked>()
        || error.is::<RunQuotaExceeded>()
        || error.is::<UnresolvedVariable>()
        || [StatusCode::FORBIDDEN, StatusCode::UNPROCESSABLE_ENTITY].contains(&error.status())
}
