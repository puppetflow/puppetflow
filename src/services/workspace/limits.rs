use crate::dto::workspace::WorkspaceLimits;
use crate::proprietary::services::feature_flags;

const TWO_FACTOR_ENFORCEMENT: &str = "two_factor_enforcement_enabled";

/// The instance limits, read once so runtime settings can be clamped synchronously.
pub struct Limits {
    retention: i64,
    timeout: i64,
    retries: i64,
    two_factor_enforcement_enabled: bool,
    disabled_message: String,
}

impl Limits {
    pub async fn current() -> laravel::Result<Self> {
        Ok(Self {
            retention: feature_flags::maximum_retention_limit().await?,
            timeout: feature_flags::maximum_timeout_seconds().await?,
            retries: feature_flags::maximum_retries_limit().await?,
            two_factor_enforcement_enabled: feature_flags::enabled(TWO_FACTOR_ENFORCEMENT).await?,
            disabled_message: feature_flags::disabled_feature_message().await?,
        })
    }
}

impl WorkspaceLimits for Limits {
    fn maximum_retention_limit(&self) -> i64 {
        self.retention
    }

    fn maximum_timeout_seconds(&self) -> i64 {
        self.timeout
    }

    fn maximum_retries_limit(&self) -> i64 {
        self.retries
    }

    fn abort_if_disabled(&self, flag: &str) -> laravel::Result<()> {
        if flag == TWO_FACTOR_ENFORCEMENT && !self.two_factor_enforcement_enabled {
            return Err(laravel::abort_with(404, self.disabled_message.clone()));
        }

        Ok(())
    }
}
