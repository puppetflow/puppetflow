use std::str::FromStr;
use std::time::Duration;

use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};
use laravel::db::sqlx::mysql::MySqlConnectOptions;
use laravel::db::sqlx::postgres::{PgConnectOptions, PgSslMode};
use laravel::db::sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqliteLockingMode, SqliteSynchronous};

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::default();
    database.default = env.get("DB_CONNECTION").unwrap_or_else(|| "pgsql".to_owned());

    database
        .add_connection("sqlite", sqlite(env))
        .add_connection("pgsql", pgsql(env))
        .add_connection("mysql", ConnectionConfig::mysql(mysql_options(env)))
        .add_connection("mariadb", ConnectionConfig::mariadb(mysql_options(env)));

    // The schema's timestamp columns hold whole seconds, so finer values would be rounded...
    for connection in database.connections.values_mut() {
        connection.time_precision = 0;
    }

    if let Some(url) = env.get::<String>("DB_URL") {
        let default = database.default.clone();
        database.add_connection(default, ConnectionConfig::new(url));
    }
    database.apply_env(env);

    database
}

fn sqlite(env: &Env) -> ConnectionConfig {
    let path = env
        .get::<String>("DB_DATABASE")
        .unwrap_or_else(|| "database/database.sqlite".to_owned());

    let journal_mode = env
        .get::<String>("DB_SQLITE_JOURNAL_MODE")
        .and_then(|mode| SqliteJournalMode::from_str(&mode).ok())
        .unwrap_or(SqliteJournalMode::Wal);
    let synchronous = env
        .get::<String>("DB_SQLITE_SYNCHRONOUS")
        .and_then(|mode| SqliteSynchronous::from_str(&mode).ok())
        .unwrap_or(SqliteSynchronous::Normal);
    let busy_timeout = env.get::<u64>("DB_SQLITE_BUSY_TIMEOUT").unwrap_or(5000);

    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(env.get::<bool>("DB_FOREIGN_KEYS").unwrap_or(true))
        .journal_mode(journal_mode)
        .synchronous(synchronous)
        .locking_mode(SqliteLockingMode::Normal)
        .busy_timeout(Duration::from_millis(busy_timeout));

    ConnectionConfig::sqlite(options)
}

fn pgsql(env: &Env) -> ConnectionConfig {
    let ssl_mode = env
        .get::<String>("DB_SSLMODE")
        .and_then(|mode| PgSslMode::from_str(&mode).ok())
        .unwrap_or(PgSslMode::Prefer);

    let options = PgConnectOptions::new()
        .host(&env.get::<String>("DB_HOST").unwrap_or_else(|| "127.0.0.1".to_owned()))
        .port(env.get("DB_PORT").unwrap_or(5432))
        .database(&env.get::<String>("DB_DATABASE").unwrap_or_else(|| "laravel".to_owned()))
        .username(&env.get::<String>("DB_USERNAME").unwrap_or_else(|| "root".to_owned()))
        .password(&env.get::<String>("DB_PASSWORD").unwrap_or_default())
        .ssl_mode(ssl_mode);

    ConnectionConfig::postgres(options)
}

fn mysql_options(env: &Env) -> MySqlConnectOptions {
    let mut options = MySqlConnectOptions::new()
        .host(&env.get::<String>("DB_HOST").unwrap_or_else(|| "127.0.0.1".to_owned()))
        .port(env.get("DB_PORT").unwrap_or(3306))
        .database(&env.get::<String>("DB_DATABASE").unwrap_or_else(|| "laravel".to_owned()))
        .username(&env.get::<String>("DB_USERNAME").unwrap_or_else(|| "root".to_owned()))
        .password(&env.get::<String>("DB_PASSWORD").unwrap_or_default())
        .charset(&env.get::<String>("DB_CHARSET").unwrap_or_else(|| "utf8mb4".to_owned()));

    if let Some(socket) = env.get::<String>("DB_SOCKET").filter(|socket| !socket.is_empty()) {
        options = options.socket(socket);
    }

    options
}
