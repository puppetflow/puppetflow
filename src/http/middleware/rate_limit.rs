use laravel::auth::Auth;
use laravel::cache;
use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;
use sha1::{Digest, Sha1};

use crate::models::User;

/// Laravel's `throttle:{max},1`: every throttled route counts a client's requests in one fixed
/// one-minute window, keyed by the user or the IP address, and each route compares that count with
/// its own maximum.
#[middleware]
pub async fn throttle(auth: Auth<User>, request: Request, next: Next, max_attempts: u32) -> laravel::Result<Response> {
    const DECAY_SECONDS: i64 = 60;

    let signature = match auth.id().await? {
        Some(id) => id.to_string(),
        None => format!("|{}", request.ip()),
    };
    let key = hex::encode(Sha1::digest(signature.as_bytes()));
    let timer = format!("{key}:timer");
    let max_attempts = i64::from(max_attempts);

    if attempts(&key).await? >= max_attempts {
        if let Some(available_at) = cache::get::<i64>(&timer).await? {
            let now = laravel::now().timestamp().as_second();
            let retry_after = (available_at - now).max(0);
            return Err(laravel::abort_with(StatusCode::TOO_MANY_REQUESTS, "Too Many Attempts.")
                .with_header("retry-after", retry_after.to_string())
                .with_header("x-ratelimit-limit", max_attempts.to_string())
                .with_header("x-ratelimit-remaining", "0")
                .with_header("x-ratelimit-reset", (now + retry_after).to_string()));
        }
        cache::forget(&key).await?;
    }

    let decay = DECAY_SECONDS.seconds();
    let now = laravel::now().timestamp().as_second();
    cache::add(&timer, now + DECAY_SECONDS, decay).await?;
    let added = cache::add(&key, 0, decay).await?;
    let hits = cache::increment(&key, 1).await?.unwrap_or(1);
    if !added && hits == 1 {
        cache::put(&key, 1, decay).await?;
    }

    let mut response = next.run(request).await;
    let remaining = (max_attempts - attempts(&key).await?).max(0);
    let headers = response.headers_mut();
    if let Ok(value) = max_attempts.to_string().parse() {
        headers.insert("x-ratelimit-limit", value);
    }
    if let Ok(value) = remaining.to_string().parse() {
        headers.insert("x-ratelimit-remaining", value);
    }

    Ok(response)
}

async fn attempts(key: &str) -> laravel::Result<i64> {
    Ok(cache::get::<i64>(key).await?.unwrap_or(0))
}
