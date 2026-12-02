use crate::models::{Flow, FlowRun, User};
use crate::services::runs::dispatcher::{self, DispatchOptions};
use crate::services::runs::{processor, terminalizer};

pub async fn dispatch(flow: &mut Flow, user: &User, options: DispatchOptions) -> laravel::Result<FlowRun> {
    dispatcher::dispatch(flow, user, options).await
}

pub async fn process(run: &mut FlowRun) -> laravel::Result<()> {
    processor::process(run).await
}

pub async fn record_terminal_failure(run: &mut FlowRun, error: serde_json::Value) -> laravel::Result<()> {
    terminalizer::record_terminal_failure(run, error).await
}
