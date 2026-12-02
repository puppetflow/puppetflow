use laravel::config::app::App;
use laravel::config::{self, Env, Section};

#[config::section]
fn app(env: &Env) -> App {
    let mut app = App::from_env(env);
    if env.get::<String>("APP_NAME").is_none() {
        app.name = "Puppetflow".to_owned();
    }
    // The runner spawns node from the user's directory, so every path derived from it must be absolute.
    if let Ok(base_path) = std::path::absolute(&app.base_path) {
        app.base_path = base_path;
    }

    app
}

/// The application settings that the framework's `app` section doesn't hold.
#[derive(Debug, Clone, Section)]
pub struct AppSettings {
    #[env("APP_SAFE_MODE", default = false)]
    pub safe_mode: bool,
    #[env("APP_SERVER_WORKERS")]
    pub server_workers: Option<String>,
    #[env(with = scheme, default = "http")]
    pub scheme: String,
    #[section(default = "UTC")]
    pub timezone: String,
    #[env("APP_DEFAULT_TIMEZONE", default = "UTC")]
    pub default_timezone: String,
    #[env("APP_LOCALE", default = "en")]
    pub locale: String,
    #[env("APP_FALLBACK_LOCALE", default = "en")]
    pub fallback_locale: String,
    #[env("APP_FAKER_LOCALE", default = "en_US")]
    pub faker_locale: String,
    #[env("APP_MAINTENANCE_DRIVER", default = "file")]
    pub maintenance_driver: String,
    #[env("APP_MAINTENANCE_STORE", default = "database")]
    pub maintenance_store: String,
}

fn scheme(env: &Env) -> Option<String> {
    let url = env.get::<String>("APP_URL")?;

    url.split_once("://")
        .map(|(scheme, _)| scheme.to_owned())
        .filter(|scheme| !scheme.is_empty())
}

/// The host of `APP_URL`, or `localhost` when it has none.
pub(crate) fn app_url_host(env: &Env) -> String {
    let url = env
        .get::<String>("APP_URL")
        .unwrap_or_else(|| "http://localhost".to_owned());
    let authority = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match host.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };

    host.to_owned()
}
