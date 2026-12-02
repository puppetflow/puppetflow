use crate::models::{Flow, Workspace};
use crate::proprietary::services::feature_flags as flags;
use crate::support::browser_language;

pub const UNLIMITED_TIMEOUT_SECONDS: i64 = 9_999_999;

/// The execution settings of a flow, resolved against its workspace defaults and the instance limits.
pub struct EffectiveSettings<'a> {
    flow: &'a Flow,
    workspace: Option<&'a Workspace>,
}

impl<'a> EffectiveSettings<'a> {
    pub fn new(flow: &'a Flow, workspace: Option<&'a Workspace>) -> Self {
        Self { flow, workspace }
    }

    pub fn viewport(&self) -> (i64, i64) {
        let width = self
            .flow
            .viewport_width
            .map(i64::from)
            .or(self.workspace.map(|workspace| i64::from(workspace.viewport_width)))
            .unwrap_or(1280);
        let height = self
            .flow
            .viewport_height
            .map(i64::from)
            .or(self.workspace.map(|workspace| i64::from(workspace.viewport_height)))
            .unwrap_or(720);

        (width, height)
    }

    pub fn keyboard_speed(&self) -> i64 {
        self.flow
            .keyboard_speed
            .map(i64::from)
            .or(self.workspace.map(|workspace| i64::from(workspace.keyboard_speed)))
            .unwrap_or(100)
    }

    pub fn user_agent(&self) -> Option<String> {
        let value = self.flow.user_agent.as_deref().unwrap_or_default().trim();
        if !value.is_empty() {
            return Some(value.to_owned());
        }

        let workspace_value = self
            .workspace
            .and_then(|workspace| workspace.default_user_agent.as_deref())
            .unwrap_or_default()
            .trim();
        if !workspace_value.is_empty() {
            return Some(workspace_value.to_owned());
        }

        Workspace::instance_default_user_agent()
    }

    pub fn language(&self) -> Option<String> {
        browser_language::normalize(self.flow.language.as_deref())
            .or_else(|| {
                browser_language::normalize(
                    self.workspace
                        .and_then(|workspace| workspace.default_language.as_deref()),
                )
            })
            .or_else(Workspace::instance_default_language)
    }

    pub async fn retention_limit(&self) -> laravel::Result<i64> {
        let (workspace_default, workspace_max) = match self.workspace {
            Some(workspace) => (retention_default(workspace).await?, retention_max(workspace).await?),
            None => (0, 0),
        };

        let mut effective = match self.flow.runs_retention_limit {
            None | Some(0) => workspace_default,
            Some(limit) => i64::from(limit),
        };

        if workspace_max > 0 && effective > 0 {
            effective = effective.min(workspace_max);
        } else if workspace_max > 0 && effective == 0 {
            effective = workspace_max;
        }

        Ok(effective)
    }

    pub async fn max_timeout_seconds(&self) -> laravel::Result<i64> {
        match self.workspace {
            Some(workspace) => max_flow_timeout_seconds(workspace).await,
            None => flags::maximum_timeout_seconds().await,
        }
    }

    pub async fn timeout_seconds(&self) -> laravel::Result<i64> {
        let mut timeout = i64::from(self.flow.timeout_seconds).max(0);
        let workspace_default = match self.workspace {
            Some(workspace) => default_flow_timeout_seconds(workspace).await?,
            None => 0,
        };
        let max = self.max_timeout_seconds().await?;

        if timeout == 0 {
            timeout = workspace_default;
        }

        if timeout == 0 {
            return Ok(if max > 0 { max } else { UNLIMITED_TIMEOUT_SECONDS });
        }

        Ok(if max > 0 { timeout.min(max) } else { timeout.max(5) })
    }

    pub async fn max_retries(&self) -> laravel::Result<i64> {
        let mut max_retries = i64::from(self.flow.max_retries).max(0);
        let (workspace_default, workspace_max) = match self.workspace {
            Some(workspace) => (
                max_retries_default(workspace).await?,
                max_retries_limit(workspace).await?,
            ),
            None => (0, flags::maximum_retries_limit().await?),
        };

        if max_retries == 0 {
            max_retries = workspace_default;
        }

        Ok(max_retries.min(workspace_max))
    }
}

pub async fn timeout_seconds(flow: &Flow) -> laravel::Result<i64> {
    let workspace = Workspace::find(&flow.workspace_id).await?;

    EffectiveSettings::new(flow, workspace.as_ref()).timeout_seconds().await
}

pub async fn max_retries(flow: &Flow) -> laravel::Result<i64> {
    let workspace = Workspace::find(&flow.workspace_id).await?;

    EffectiveSettings::new(flow, workspace.as_ref()).max_retries().await
}

async fn retention_max(workspace: &Workspace) -> laravel::Result<i64> {
    Ok(smallest_positive(
        flags::maximum_retention_limit().await?,
        i64::from(workspace.runs_retention_max).max(0),
    ))
}

async fn retention_default(workspace: &Workspace) -> laravel::Result<i64> {
    Ok(cap_by_positive_max(
        i64::from(workspace.runs_retention_default).max(0),
        retention_max(workspace).await?,
    ))
}

async fn max_flow_timeout_seconds(workspace: &Workspace) -> laravel::Result<i64> {
    Ok(smallest_positive(
        flags::maximum_timeout_seconds().await?,
        i64::from(workspace.max_flow_timeout_seconds).max(0),
    ))
}

async fn default_flow_timeout_seconds(workspace: &Workspace) -> laravel::Result<i64> {
    Ok(cap_by_positive_max(
        i64::from(workspace.default_flow_timeout_seconds).max(0),
        max_flow_timeout_seconds(workspace).await?,
    ))
}

async fn max_retries_default(workspace: &Workspace) -> laravel::Result<i64> {
    let default = i64::from(workspace.max_retries_default).max(0);
    let workspace_max = i64::from(workspace.max_retries_max).max(0);
    let effective_max = max_retries_limit(workspace).await?;

    if effective_max <= 0 {
        return Ok(0);
    }
    if workspace_max > 0 && default == 0 {
        return Ok(effective_max);
    }

    Ok(if default > 0 { default.min(effective_max) } else { 0 })
}

async fn max_retries_limit(workspace: &Workspace) -> laravel::Result<i64> {
    let global_max = flags::maximum_retries_limit().await?;
    let workspace_max = i64::from(workspace.max_retries_max).max(0);

    Ok(if workspace_max > 0 {
        workspace_max.min(global_max)
    } else {
        global_max
    })
}

fn smallest_positive(left: i64, right: i64) -> i64 {
    [left, right].into_iter().filter(|limit| *limit > 0).min().unwrap_or(0)
}

fn cap_by_positive_max(value: i64, max: i64) -> i64 {
    if max <= 0 {
        return value;
    }
    if value == 0 {
        return max;
    }

    if value > 0 { value.min(max) } else { value }
}
