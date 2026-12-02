use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::config::services::BrowserStream;
use crate::models::FlowRun;

pub const ROLE_PRODUCER: &str = "producer";
pub const ROLE_VIEWER: &str = "viewer";
pub const ROLE_CONTROLLER: &str = "controller";

/// A live view token of a run for one role, valid until `expires` (a Unix timestamp).
pub struct StreamToken {
    pub expires: i64,
    pub token: String,
}

pub fn issue(run: &FlowRun, role: &str, ttl_seconds: Option<i64>) -> laravel::Result<StreamToken> {
    if ![ROLE_PRODUCER, ROLE_VIEWER, ROLE_CONTROLLER].contains(&role) {
        return Err(laravel::Error::msg("Invalid browser stream role."));
    }

    let config = laravel::config();
    let stream = config.section::<BrowserStream>();
    let secret = stream.secret.as_deref().unwrap_or_default();
    if secret.len() < 32 {
        return Err(laravel::Error::msg(
            "BROWSER_STREAM_SECRET must contain at least 32 characters.",
        ));
    }

    if role != ROLE_PRODUCER && run.status != "running" {
        return Err(laravel::abort_with(409, "Run is not active for live view."));
    }

    let is_producer = role == ROLE_PRODUCER;
    let (default_ttl, max_ttl) = if is_producer {
        (stream.producer_token_ttl, stream.producer_max_token_ttl)
    } else {
        (stream.token_ttl, stream.max_token_ttl)
    };
    let requested = if is_producer {
        ttl_seconds.unwrap_or(default_ttl).max(default_ttl)
    } else {
        ttl_seconds.unwrap_or(default_ttl)
    };
    let ttl = requested.min(max_ttl).max(1);
    let expires = laravel::now().timestamp().as_second() + ttl;

    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
    mac.update(format!("{}:{role}:{expires}", run.id).as_bytes());

    Ok(StreamToken {
        expires,
        token: hex::encode(mac.finalize().into_bytes()),
    })
}

pub fn public_url(run: &FlowRun, role: &str) -> String {
    let config = laravel::config();
    let base_url = config
        .section::<BrowserStream>()
        .public_url
        .trim_end_matches('/')
        .to_owned();
    let path = if role == ROLE_PRODUCER { "puppetflow" } else { "stream" };

    format!("{base_url}/{path}/{}", run.id)
}

pub fn protocol(token: &StreamToken) -> String {
    format!("puppetflow-v1.{}.{}", token.expires, token.token)
}
