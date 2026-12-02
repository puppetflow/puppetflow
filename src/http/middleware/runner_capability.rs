use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use laravel::axum::extract::FromRequestParts;
use laravel::axum::http::request::Parts;
use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;
use laravel::rate_limit::{self, Limit};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::config::puppetflow::{Puppetflow, RUNNER_MAX_TOKEN_TTL_SECONDS, RunnerApi};
use crate::models::FlowRun;

pub const AUDIENCE: &str = "puppetflow-runner";

const VERSION: i64 = 1;

pub mod scope {
    pub const MAILBOX_CLAIM: &str = "mailbox.claim";
    pub const MAILBOX_RENEW: &str = "mailbox.renew";
    pub const AI_EXECUTE: &str = "ai.execute";
    pub const MCP_TOOLS: &str = "mcp.tools";
    pub const DATA_TABLE_READ: &str = "data-table.read";
    pub const DATA_TABLE_WRITE: &str = "data-table.write";
    pub const DATA_TABLE_SCHEMA: &str = "data-table.schema";
    pub const MEDIA_READ: &str = "media.read";
    pub const WAITING_DECLARE: &str = "waiting.declare";
    pub const WAITING_CONSUME: &str = "waiting.consume";
    pub const WAITING_CLEAR: &str = "waiting.clear";
}

/// The run a runner capability token was issued for, and the token's claims.
#[derive(Clone, Debug)]
pub struct RunnerCapability {
    pub run: FlowRun,
    pub claims: Map<String, Value>,
}

impl<S: Send + Sync> FromRequestParts<S> for RunnerCapability {
    type Rejection = laravel::Error;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> laravel::Result<Self> {
        parts.extensions.get::<Self>().cloned().ok_or_else(|| {
            laravel::Error::msg("the route has no runner capability: add `authenticate_runner_capability`")
        })
    }
}

/// Authenticates the internal runner API with the run's signed capability token, which must grant `scope`.
#[middleware]
pub async fn authenticate_runner_capability(
    mut request: Request,
    next: Next,
    scope: &'static str,
) -> laravel::Result<Response> {
    let config = laravel::config();
    let runner_api = &config.section::<Puppetflow>().runner_api;
    let token = request.bearer_token().unwrap_or_default().to_owned();
    let resolved = if token.is_empty() {
        None
    } else {
        resolve(runner_api, &token).await?
    };
    let Some(capability) = resolved else {
        return Ok(rejection(
            StatusCode::UNAUTHORIZED,
            "Invalid or expired runner capability.",
        ));
    };

    let key = format!("runner-capability:{}", hex::encode(Sha256::digest(&token)));
    let max_attempts = u32::try_from(runner_api.rate_limit_per_minute.max(10)).unwrap_or(u32::MAX);
    if rate_limit::attempt(&key, Limit::per_minute(max_attempts))
        .await?
        .is_err()
    {
        return Ok(rejection(
            StatusCode::TOO_MANY_REQUESTS,
            "Runner capability rate limit exceeded.",
        ));
    }

    if capability.run.status != "running" {
        return Ok(rejection(StatusCode::CONFLICT, "Runner is no longer active."));
    }
    let allowed = capability
        .claims
        .get("scopes")
        .and_then(Value::as_array)
        .is_some_and(|scopes| scopes.iter().any(|granted| granted.as_str() == Some(scope)));
    if !allowed {
        return Ok(rejection(
            StatusCode::FORBIDDEN,
            "Runner capability does not allow this operation.",
        ));
    }

    request.extensions_mut().insert(capability);

    Ok(next.run(request).await)
}

/// The run and claims of a valid, unexpired capability token, or `None`.
pub async fn resolve(runner_api: &RunnerApi, token: &str) -> laravel::Result<Option<RunnerCapability>> {
    let Some((payload, signature)) = token.split_once('.').filter(|(_, signature)| !signature.contains('.')) else {
        return Ok(None);
    };
    if !constant_time_eq(&sign(runner_api, payload)?, signature) {
        return Ok(None);
    }
    let Some(claims) = URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()
        .and_then(|decoded| serde_json::from_slice::<Map<String, Value>>(&decoded).ok())
    else {
        return Ok(None);
    };
    if !claims_are_valid(runner_api, &claims) {
        return Ok(None);
    }

    let Some(run_id) = claims.get("run_id").and_then(numeric) else {
        return Ok(None);
    };

    Ok(FlowRun::find(run_id).await?.map(|run| RunnerCapability { run, claims }))
}

/// The base64url HMAC-SHA256 signature of a capability payload.
pub fn sign(runner_api: &RunnerApi, payload: &str) -> laravel::Result<String> {
    let secret = runner_api.secret.as_deref().unwrap_or_default();
    if secret.len() < 32 {
        return Err(laravel::Error::msg(
            "RUNNER_API_SECRET must contain at least 32 characters.",
        ));
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(payload.as_bytes());

    Ok(URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes()))
}

pub fn key_id(runner_api: &RunnerApi) -> &str {
    if runner_api.key_id.is_empty() {
        "v1"
    } else {
        &runner_api.key_id
    }
}

pub fn max_token_ttl_seconds(runner_api: &RunnerApi) -> i64 {
    RUNNER_MAX_TOKEN_TTL_SECONDS.min(runner_api.max_token_ttl_seconds.max(30))
}

fn claims_are_valid(runner_api: &RunnerApi, claims: &Map<String, Value>) -> bool {
    let now = laravel::now().timestamp().as_second();
    let clock_skew = runner_api.clock_skew_seconds.max(0);
    let (Some(_), Some(iat), Some(exp)) = (
        claims.get("run_id").and_then(numeric),
        claims.get("iat").and_then(numeric),
        claims.get("exp").and_then(numeric),
    ) else {
        return false;
    };
    let jti_is_valid = claims
        .get("jti")
        .and_then(Value::as_str)
        .is_some_and(|jti| jti.len() >= 16);
    let scopes_are_valid = claims
        .get("scopes")
        .and_then(Value::as_array)
        .is_some_and(|scopes| scopes.iter().all(Value::is_string));

    claims.get("v").and_then(Value::as_i64) == Some(VERSION)
        && claims.get("kid").and_then(Value::as_str) == Some(key_id(runner_api))
        && claims.get("aud").and_then(Value::as_str) == Some(AUDIENCE)
        && jti_is_valid
        && scopes_are_valid
        && iat <= now + clock_skew
        && exp >= now
        && exp > iat
        && exp - iat <= max_token_ttl_seconds(runner_api)
}

fn numeric(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number.as_i64().or_else(|| number.as_f64().map(|float| float as i64)),
        Value::String(string) => string.trim().parse::<f64>().ok().map(|float| float as i64),
        _ => None,
    }
}

fn constant_time_eq(expected: &str, given: &str) -> bool {
    expected.len() == given.len()
        && expected
            .bytes()
            .zip(given.bytes())
            .fold(0, |difference, (left, right)| difference | (left ^ right))
            == 0
}

fn rejection(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "message": message }))).into_response()
}
