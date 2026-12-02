use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::http::middleware::runner_capability::RunnerCapability;
use crate::services::data_table::runtime;

const MAX_BODY_BYTES: usize = 1_048_576;
const MAX_FIELDS: usize = 20;

pub async fn read(RunnerCapability { run, .. }: RunnerCapability, request: Request) -> laravel::Result<Json<Value>> {
    let payload = payload(&request)?;

    Ok(Json(json!({ "data": runtime::read(&run, &payload).await? })))
}

pub async fn write(RunnerCapability { run, .. }: RunnerCapability, request: Request) -> laravel::Result<Json<Value>> {
    let payload = payload(&request)?;

    Ok(Json(json!({ "data": runtime::write(&run, &payload).await? })))
}

pub async fn schema(RunnerCapability { run, .. }: RunnerCapability, request: Request) -> laravel::Result<Json<Value>> {
    let payload = payload(&request)?;

    Ok(Json(json!({ "data": runtime::schema(&run, &payload).await? })))
}

fn payload(request: &Request) -> laravel::Result<Map<String, Value>> {
    let body = request.content().map(|body| body.as_ref()).unwrap_or_default();
    if body.len() > MAX_BODY_BYTES {
        return Err(laravel::abort_with(413, "The Data Table request body is too large."));
    }
    let payload = match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(payload)) => payload,
        _ => Map::new(),
    };
    if payload.len() > MAX_FIELDS {
        return Err(laravel::abort_with(
            422,
            "The Data Table request contains too many fields.",
        ));
    }

    Ok(payload)
}
