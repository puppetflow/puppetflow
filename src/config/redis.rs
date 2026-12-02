use laravel::config::redis::{ConnectionConfig, Redis};
use laravel::config::{self, Env};

#[config::section]
fn redis(env: &Env) -> Redis {
    if env.get::<String>("REDIS_URL").is_some() {
        return Redis::from_env(env);
    }

    let url = server_url(env);
    let mut redis = Redis::from_env(env);
    redis
        .add_connection(
            "default",
            ConnectionConfig::new(&url).database(env.get("REDIS_DB").unwrap_or(0)),
        )
        .add_connection(
            "cache",
            ConnectionConfig::new(&url).database(env.get("REDIS_CACHE_DB").unwrap_or(1)),
        );

    redis
}

fn server_url(env: &Env) -> String {
    let host = env
        .get::<String>("REDIS_HOST")
        .unwrap_or_else(|| "127.0.0.1".to_owned());
    let port = env.get::<String>("REDIS_PORT").unwrap_or_else(|| "6379".to_owned());
    let username = env.get::<String>("REDIS_USERNAME").unwrap_or_default();
    let password = env
        .get::<String>("REDIS_PASSWORD")
        .filter(|password| password != "null");
    let scheme = if env.get::<String>("REDIS_SCHEME").is_some_and(|scheme| scheme == "tls") {
        "rediss"
    } else {
        "redis"
    };

    let credentials = match password {
        Some(password) => format!("{}:{}@", encode(&username), encode(&password)),
        None if !username.is_empty() => format!("{}@", encode(&username)),
        None => String::new(),
    };

    format!("{scheme}://{credentials}{host}:{port}")
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
