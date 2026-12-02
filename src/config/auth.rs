use laravel::config::{Env, Section};

/// The authentication settings that the framework's sections don't hold.
#[derive(Debug, Clone, Section)]
pub struct AuthSettings {
    #[env(with = password_timeout, default = 10_800)]
    pub password_timeout: i64,
    #[env(with = magic_link_resend_seconds, default = 60)]
    pub magic_link_resend_seconds: i64,
}

impl AuthSettings {
    /// Seconds before another sign-in code can be sent to the same address.
    pub fn resend_after_seconds(&self) -> i64 {
        self.magic_link_resend_seconds.max(1)
    }
}

fn password_timeout(env: &Env) -> Option<i64> {
    integer(env, "AUTH_PASSWORD_TIMEOUT")
}

fn magic_link_resend_seconds(env: &Env) -> Option<i64> {
    integer(env, "AUTH_MAGIC_LINK_RESEND_SECONDS")
}

fn integer(env: &Env, name: &str) -> Option<i64> {
    let value = env.get::<String>(name)?;
    let value = value.trim();

    value
        .parse::<i64>()
        .ok()
        .or_else(|| value.parse::<f64>().ok().map(|value| value as i64))
}
