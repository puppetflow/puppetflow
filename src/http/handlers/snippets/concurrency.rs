use laravel::validation::InvalidInput;
use serde_json::Value;

use crate::models::Snippet;
use crate::services::flow::persistence;
use crate::support::coerce;

/// The draft timestamp the client last read, to refuse overwriting newer changes.
#[laravel::input]
#[validate(authenticated)]
pub struct Concurrency {
    pub client_updated_at: Option<String>,
    #[serde(default)]
    pub force_current_version: Option<Value>,
}

pub fn ensure_current(concurrency: &Concurrency, snippet: &Snippet, message: &str) -> laravel::Result<()> {
    if concurrency.force_current_version.as_ref().is_some_and(coerce::to_bool) {
        return Ok(());
    }
    let Some(client) = concurrency
        .client_updated_at
        .as_deref()
        .filter(|value| !value.is_empty())
        .and_then(|value| persistence::timestamp(&Value::String(value.to_owned())))
    else {
        return Ok(());
    };

    match snippet.content_updated_at.or(snippet.updated_at) {
        Some(server) if server > client => Err(InvalidInput::new().with("client_updated_at", message).into()),
        _ => Ok(()),
    }
}
