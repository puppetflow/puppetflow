use laravel::auth::policy;

use crate::models::{Flow, FlowRun, User};
use crate::proprietary::policies::FlowPolicy;

pub struct FlowRunPolicy;

#[policy]
impl FlowRunPolicy {
    pub async fn view(user: &User, run: &FlowRun) -> laravel::Result<bool> {
        let Some(flow) = Self::flow(run).await? else {
            return Ok(false);
        };

        Ok(Self::triggered_by(user, run) || FlowPolicy::view_runs(user, &flow).await?)
    }

    pub async fn delete(user: &User, run: &FlowRun) -> laravel::Result<bool> {
        match Self::flow(run).await? {
            Some(flow) => FlowPolicy::update(user, &flow).await,
            None => Ok(false),
        }
    }

    pub async fn continue_run(user: &User, run: &FlowRun) -> laravel::Result<bool> {
        Self::can_control(user, run).await
    }

    pub async fn kill_run(user: &User, run: &FlowRun) -> laravel::Result<bool> {
        Self::can_control(user, run).await
    }
}

impl FlowRunPolicy {
    async fn can_control(user: &User, run: &FlowRun) -> laravel::Result<bool> {
        let Some(flow) = Self::flow(run).await? else {
            return Ok(false);
        };

        if Self::triggered_by(user, run) && FlowPolicy::view(user, &flow).await? {
            return Ok(true);
        }

        FlowPolicy::update(user, &flow).await
    }

    fn triggered_by(user: &User, run: &FlowRun) -> bool {
        run.triggered_by.as_deref() == Some(user.id.as_str())
    }

    async fn flow(run: &FlowRun) -> laravel::Result<Option<Flow>> {
        if let Some(flow) = run.flow.try_loaded() {
            return Ok(Some(flow.clone()));
        }

        Flow::find(&run.flow_id).await
    }
}
