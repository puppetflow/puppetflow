use laravel::config::session::{Driver, Session};
use laravel::config::{self, Env};
use laravel::str::Str;

#[config::section]
fn session(env: &Env) -> Session {
    let mut session = Session::from_env(env);

    session.driver = match env.get::<String>("SESSION_DRIVER") {
        None => Driver::Database,
        Some(driver) if driver.eq_ignore_ascii_case("array") => Driver::Memory,
        Some(_) => session.driver,
    };

    if env.get::<String>("SESSION_COOKIE").is_none() {
        let name = env.get::<String>("APP_NAME").unwrap_or_else(|| "puppetflow".to_owned());
        session.cookie = format!("{}-core-session", name.slug());
    }

    session
}
