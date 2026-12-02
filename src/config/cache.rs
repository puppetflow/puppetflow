use laravel::config::cache::{Cache, StoreConfig};
use laravel::config::{self, Env};

#[config::section]
fn cache(env: &Env) -> Cache {
    let mut cache = Cache::from_env(env);
    if env.get::<String>("CACHE_STORE").is_none() {
        cache.default = "database".to_owned();
    }

    // Stores named like the ones an existing `.env` may select...
    let database = cache.stores.get("database").cloned().unwrap_or(StoreConfig::Memory);
    cache
        .add_store("array", StoreConfig::Memory)
        .add_store("file", database)
        .add_store("null", StoreConfig::Discard)
        .add_store("failover", StoreConfig::failover(["database", "array"]));

    cache
}
