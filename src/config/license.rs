use std::path::PathBuf;

use laravel::config::{Env, Section};

#[derive(Debug, Clone, Section)]
pub struct License {
    #[env("LICENSE_SERVER_URL", default = "https://lic.puppetflow.com")]
    pub server_url: String,
    #[env(with = app_version)]
    pub app_version: Option<String>,
    #[env(with = managed_license)]
    pub managed_license: bool,
    #[section(default = 12)]
    pub timeout: u64,
}

fn app_version(env: &Env) -> Option<String> {
    env.get("APP_VERSION").or_else(|| {
        let base = env.get::<PathBuf>("APP_BASE_PATH").unwrap_or_default();
        let version = std::fs::read_to_string(base.join("version.txt")).ok()?;

        Some(version.trim().to_owned()).filter(|version| !version.is_empty())
    })
}

fn managed_license(env: &Env) -> Option<bool> {
    Some(
        env.get::<String>("LICENSE_MANAGED")
            .is_some_and(|value| !value.trim().is_empty()),
    )
}
