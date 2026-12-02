use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::str;
use serde_json::json;

use crate::config::puppetflow::Puppetflow;
use crate::http::middleware::runner_capability::{self, AUDIENCE};
use crate::models::FlowRun;

pub use crate::http::middleware::runner_capability::scope;

pub const TOKEN_GRACE_SECONDS: i64 = 60;

/// A signed capability token and its expiry as a Unix timestamp.
pub struct IssuedCapability {
    pub token: String,
    pub expires: i64,
}

/// Signs a token that lets the runtime of `run` call the internal runner API with `scopes`.
pub fn issue(run: &FlowRun, ttl_seconds: i64, scopes: &[&str]) -> laravel::Result<IssuedCapability> {
    let config = laravel::config();
    let runner_api = &config.section::<Puppetflow>().runner_api;
    let issued_at = laravel::now().timestamp().as_second();
    let expires = issued_at
        + ttl_seconds
            .max(30)
            .min(runner_capability::max_token_ttl_seconds(runner_api));

    let mut unique: Vec<String> = Vec::new();
    for scope in scopes
        .iter()
        .map(|scope| scope.trim())
        .filter(|scope| !scope.is_empty())
    {
        if !unique.iter().any(|existing| existing == scope) {
            unique.push(scope.to_owned());
        }
    }
    if unique.is_empty() {
        return Err(laravel::Error::msg("Runner capability requires at least one scope."));
    }

    let claims = json!({
        "v": 1,
        "kid": runner_capability::key_id(runner_api),
        "aud": AUDIENCE,
        "run_id": run.id,
        "iat": issued_at,
        "exp": expires,
        "jti": str::random(24),
        "scopes": unique,
    });
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_string(&claims)?.replace('/', "\\/"));
    let signature = runner_capability::sign(runner_api, &payload)?;

    Ok(IssuedCapability {
        token: format!("{payload}.{signature}"),
        expires,
    })
}
