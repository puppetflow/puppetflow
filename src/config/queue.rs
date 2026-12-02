use laravel::config::queue::{ConnectionConfig, DatabaseQueue, Queue};
use laravel::config::{self, Env};

#[config::section]
fn queue(env: &Env) -> Queue {
    let mut queue = Queue::from_env(env);

    // Connections named like the ones an existing `.env` may select...
    queue
        .add_connection("null", ConnectionConfig::Discard)
        .add_connection("deferred", ConnectionConfig::Sync)
        .add_connection("background", ConnectionConfig::Sync)
        .add_connection("failover", DatabaseQueue::from_env(env));

    queue
}
