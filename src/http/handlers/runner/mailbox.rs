use laravel::prelude::*;
use serde_json::json;

use crate::http::middleware::runner_capability::RunnerCapability;
use crate::services::mailbox::run_queue;

#[laravel::input]
#[validate(anyone)]
pub struct ClaimMessage {
    #[validate(required, max_length(255))]
    watcher: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct RenewLease {
    #[validate(required, min_value(1))]
    message_id: i64,
    #[validate(required, min_length(64), max_length(64))]
    claim_token: String,
}

pub async fn claim(
    RunnerCapability { run, .. }: RunnerCapability,
    Valid(input): Valid<ClaimMessage>,
) -> laravel::Result<Response> {
    if run.status != "running" {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({ "message": "Mailbox run is no longer active." })),
        )
            .into_response());
    }

    Ok(match run_queue::claim(&run, &input.watcher).await? {
        Some(claim) => Json(claim).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

pub async fn renew(
    RunnerCapability { run, .. }: RunnerCapability,
    Valid(input): Valid<RenewLease>,
) -> laravel::Result<Response> {
    let Some(lease_expires_at) = run_queue::renew_lease(&run, input.message_id, &input.claim_token).await? else {
        return Ok((
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "Mailbox message claim was not found." })),
        )
            .into_response());
    };

    Ok(Json(json!({
        "lease_expires_at": lease_expires_at.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
    }))
    .into_response())
}
