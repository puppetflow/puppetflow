// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::http::StatusCode;
use laravel::prelude::*;
use serde_json::json;

use crate::config::puppetflow::Puppetflow;
use crate::proprietary::services::flow::source;

const DEFAULT_MAX_PAYLOAD_BYTES: i64 = 10 * 1024 * 1024;

pub async fn github(Params(webhook_id): Params<String>, request: Request) -> laravel::Result<Response> {
    handle("github", &webhook_id, &request).await
}

pub async fn gitlab(Params(webhook_id): Params<String>, request: Request) -> laravel::Result<Response> {
    handle("gitlab", &webhook_id, &request).await
}

pub async fn gitea(Params(webhook_id): Params<String>, request: Request) -> laravel::Result<Response> {
    handle("gitea", &webhook_id, &request).await
}

pub async fn bitbucket(Params(webhook_id): Params<String>, request: Request) -> laravel::Result<Response> {
    handle("bitbucket", &webhook_id, &request).await
}

async fn handle(provider: &str, webhook_id: &str, request: &Request) -> laravel::Result<Response> {
    let configured = laravel::config()
        .section::<Puppetflow>()
        .repository_webhook_max_payload_bytes;
    let max_bytes = if configured > 0 {
        configured.max(1024)
    } else {
        DEFAULT_MAX_PAYLOAD_BYTES
    };
    let body: &[u8] = request.content().map_or(&[], |content| content.as_ref());
    if i64::try_from(body.len()).unwrap_or(i64::MAX) > max_bytes {
        return Err(laravel::abort_with(413, "Webhook payload is too large."));
    }

    let result = source::process_webhook(provider, webhook_id, request, body).await?;
    if !result.authenticated {
        return Ok((StatusCode::UNAUTHORIZED, Json(json!({ "status": "unauthorized" }))).into_response());
    }
    if !result.valid_payload {
        return Ok((StatusCode::BAD_REQUEST, Json(json!({ "status": "invalid_payload" }))).into_response());
    }

    Ok(Json(json!({ "status": "ok", "synced": result.synced })).into_response())
}
