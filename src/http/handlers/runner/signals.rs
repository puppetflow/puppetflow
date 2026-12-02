use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::json;

use crate::http::middleware::runner_capability::RunnerCapability;
use crate::services::runtime::signals::{self, SignalResult};

#[laravel::input]
#[validate(anyone)]
pub struct DeclareWaiting {
    #[validate(required, uuid)]
    wait_id: String,
    #[validate(max_length(10000))]
    validation_message: Option<String>,
}

#[laravel::input]
#[validate(anyone)]
pub struct WaitGeneration {
    #[validate(required, uuid)]
    wait_id: String,
}

pub async fn declare_waiting(
    RunnerCapability { run, .. }: RunnerCapability,
    Valid(input): Valid<DeclareWaiting>,
) -> laravel::Result<Response> {
    let result = signals::declare_waiting(run.id, uuid(&input.wait_id)?, input.validation_message).await?;
    if result != SignalResult::Accepted {
        return Ok(conflict("A different wait generation is already active."));
    }

    Ok(Json(json!({
        "wait_id": input.wait_id,
        "waiting": true,
    }))
    .into_response())
}

pub async fn consume_continuation(
    RunnerCapability { run, .. }: RunnerCapability,
    Valid(input): Valid<WaitGeneration>,
) -> laravel::Result<Response> {
    Ok(
        match signals::consume_continuation(run.id, uuid(&input.wait_id)?).await? {
            SignalResult::Pending => StatusCode::NO_CONTENT.into_response(),
            SignalResult::Continued => Json(json!({ "continued": true })).into_response(),
            _ => conflict("Wait generation is no longer active."),
        },
    )
}

pub async fn clear_waiting(
    RunnerCapability { run, .. }: RunnerCapability,
    Valid(input): Valid<WaitGeneration>,
) -> laravel::Result<Json<serde_json::Value>> {
    let cleared = signals::clear_waiting(run.id, uuid(&input.wait_id)?).await?;

    Ok(Json(json!({ "cleared": cleared })))
}

fn uuid(value: &str) -> laravel::Result<Uuid> {
    value.parse::<Uuid>().map_err(|_| laravel::abort(422))
}

fn conflict(message: &str) -> Response {
    (StatusCode::CONFLICT, Json(json!({ "message": message }))).into_response()
}
