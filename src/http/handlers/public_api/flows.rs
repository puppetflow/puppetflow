use laravel::auth::Authenticated;
use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use super::{authorized_flow, error, json_status};
use crate::models::User;
use crate::services::runs::dispatcher::DispatchOptions;
use crate::services::runs::runner;

#[derive(serde::Deserialize)]
pub struct FlowParams {
    id: String,
}

pub async fn trigger(
    Authenticated(user): Authenticated<User>,
    Params(params): Params<FlowParams>,
    request: Request,
) -> laravel::Result<Response> {
    let mut flow = match authorized_flow(&params.id, &user).await? {
        Ok(flow) => flow,
        Err(response) => return Ok(response),
    };
    let input: Map<String, Value> = request.parse().unwrap_or_default();

    let options = DispatchOptions {
        input,
        trigger_type: "api".to_owned(),
        ..DispatchOptions::default()
    };
    let run = match runner::dispatch(&mut flow, &user, options).await {
        Ok(run) => run,
        Err(failure) if failure.status() == StatusCode::FORBIDDEN && !failure.is::<InvalidInput>() => {
            return Ok(error(403, &failure.to_string()));
        }
        Err(failure) => return Err(failure),
    };

    Ok(json_status(
        StatusCode::ACCEPTED,
        json!({
            "run_id": run.id,
            "flow_id": flow.id,
            "status": run.status,
        }),
    ))
}
