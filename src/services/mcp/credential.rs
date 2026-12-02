use laravel::db::{self, col, values};
use laravel::validation::InvalidInput;
use serde_json::{Map, Value};

use crate::models::McpCredential;
use crate::support::crypt::SafeEncrypted;

/// MCP credential configs are stored with the ciphertext inside a JSON string, so they're read
/// and written here rather than through the model's column.
type Config = SafeEncrypted<Value, true>;

/// The credential's decrypted configuration as an object.
pub async fn config(credential: &McpCredential) -> laravel::Result<Map<String, Value>> {
    let stored = db::table("mcp_credentials")
        .filter(col("id").eq(&credential.id))
        .value::<Config>("config")
        .await?;

    Ok(match stored.map(Config::into_inner) {
        Some(Value::Object(config)) => config,
        _ => Map::new(),
    })
}

pub async fn store_config(credential: &McpCredential, config: Map<String, Value>) -> laravel::Result<()> {
    db::table("mcp_credentials")
        .filter(col("id").eq(&credential.id))
        .update(values! {
            config: Config::new(Value::Object(config))?,
            updated_at: laravel::now().timestamp(),
        })
        .await?;

    Ok(())
}

pub fn encrypted(config: Map<String, Value>) -> laravel::Result<Config> {
    Config::new(Value::Object(config))
}

pub fn endpoint(config: &Map<String, Value>) -> Option<String> {
    config
        .get("endpoint")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|endpoint| !endpoint.is_empty())
        .map(str::to_owned)
}

pub fn required_endpoint(config: &Map<String, Value>) -> laravel::Result<String> {
    endpoint(config).ok_or_else(|| {
        InvalidInput::new()
            .with("endpoint", "The MCP credential does not define an endpoint.")
            .into()
    })
}

pub fn transport(config: &Map<String, Value>) -> &'static str {
    if config.get("transport").and_then(Value::as_str) == Some("sse") {
        "sse"
    } else {
        "httpStreamable"
    }
}
