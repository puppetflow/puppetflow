use std::collections::HashMap;

use hmac::{Hmac, KeyInit, Mac};
use laravel::http::client;
use laravel::prelude::*;
use serde_json::{Value, json};
use sha2::Sha256;

use crate::config::puppetflow::Puppetflow;
use crate::dto::library::LibraryStats;

/// The public blueprints catalog, or `None` when the Blueprints API is unreachable.
pub async fn catalog() -> Option<Value> {
    let response = client::get(base_url()?).timeout(15.seconds()).await.ok()?;
    if !response.successful() {
        return None;
    }

    response.json::<Value>().ok().filter(is_array)
}

/// Download and upvote counts by catalog key, empty when the Blueprints API is unreachable.
pub async fn stats(keys: &[String], identity_hash: Option<&str>) -> HashMap<String, LibraryStats> {
    if keys.is_empty() {
        return HashMap::new();
    }
    let Some(base_url) = base_url() else {
        return HashMap::new();
    };

    let mut query = vec![("keys", keys.join(","))];
    if let Some(identity_hash) = identity_hash.filter(|hash| !hash.is_empty() && *hash != "0") {
        query.push(("identity_hash", identity_hash.to_owned()));
    }
    let Ok(response) = client::get(format!("{base_url}/stats"))
        .query(query)
        .timeout(5.seconds())
        .await
    else {
        return HashMap::new();
    };
    if !response.successful() {
        return HashMap::new();
    }

    match response
        .json::<Value>()
        .ok()
        .and_then(|payload| payload.get("stats").cloned())
    {
        Some(Value::Object(stats)) => stats
            .iter()
            .map(|(key, value)| (key.clone(), LibraryStats::from_value(value)))
            .collect(),
        _ => HashMap::new(),
    }
}

pub async fn record_event(external_id: i64, event: &str, identity_hash: &str, metadata: Value) -> Option<LibraryStats> {
    let response = client::post(format!("{}/{external_id}/events", base_url()?))
        .json(json!({
            "event": event,
            "identity_hash": identity_hash,
            "source_app": "core",
            "metadata": metadata,
        }))
        .timeout(5.seconds())
        .await
        .ok()?;
    if !response.successful() {
        return None;
    }

    response
        .json::<Value>()
        .ok()
        .and_then(|payload| payload.get("stats").cloned())
        .filter(is_array)
        .map(|stats| LibraryStats::from_value(&stats))
}

pub async fn upvote(external_id: i64, identity_hash: &str, metadata: Value) -> Option<Value> {
    let response = client::post(format!("{}/{external_id}/upvote", base_url()?))
        .json(json!({
            "identity_hash": identity_hash,
            "metadata": metadata,
        }))
        .timeout(5.seconds())
        .await
        .ok()?;
    if !response.successful() {
        return None;
    }

    response.json::<Value>().ok().filter(is_array)
}

/// Identifies a workspace member to the Blueprints API without revealing who they are.
pub fn identity_hash(workspace_id: Option<&str>, user_id: Option<&str>) -> String {
    let payload = format!(
        "{}:{}",
        workspace_id.filter(|id| !id.is_empty() && *id != "0").unwrap_or("none"),
        user_id.filter(|id| !id.is_empty() && *id != "0").unwrap_or("none"),
    );
    let app_key = laravel::config().app.key.clone().unwrap_or_default();
    let key = if app_key.is_empty() || app_key == "0" {
        "puppetflow-library".to_owned()
    } else {
        app_key
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(payload.as_bytes());

    hex::encode(mac.finalize().into_bytes())
}

fn base_url() -> Option<String> {
    let configured = laravel::config().section::<Puppetflow>().blueprints_api_url.clone();

    (!configured.is_empty()).then(|| configured.trim_end_matches('/').to_owned())
}

fn is_array(value: &Value) -> bool {
    matches!(value, Value::Array(_) | Value::Object(_))
}
