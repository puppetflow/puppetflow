use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowTrigger, User};
use crate::services::runs::dispatcher::DispatchOptions;
use crate::services::runs::runner;
use crate::support::json as php_json;

use super::query;

pub async fn handle(Params(token): Params<String>, request: Request) -> laravel::Result<Response> {
    let config = laravel::config();
    let settings = config.section::<Puppetflow>();
    let max_payload_bytes = limit(settings.trigger_max_payload_bytes);
    let content: &[u8] = request.content().map_or(&[], |content| content.as_ref());
    if i64::try_from(content.len()).unwrap_or(i64::MAX) > max_payload_bytes {
        return Err(laravel::abort_with(413, "Trigger payload is too large."));
    }

    let trigger = FlowTrigger::query()
        .filter(FlowTrigger::token.eq(&token))
        .filter(FlowTrigger::kind.eq("webhook"))
        .filter(FlowTrigger::is_active.eq(true))
        .first()
        .await?;
    let Some(mut trigger) = trigger else {
        return Ok((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Invalid or inactive trigger." })),
        )
            .into_response());
    };

    let mut flow = Flow::find(trigger.flow_id.clone())
        .await?
        .ok_or_else(|| laravel::abort(404))?;

    let mut input = trigger.input_template.as_ref().map(php_array).unwrap_or_default();
    let merge_post_data = trigger
        .config
        .as_ref()
        .and_then(|config| config.get("merge_post_data"))
        .is_some_and(crate::support::coerce::truthy);
    if merge_post_data {
        let post_data = resolve_payload(&request, content);
        assert_payload_complexity(
            &post_data,
            limit(settings.trigger_max_fields),
            limit(settings.trigger_max_depth),
        )?;
        input = array_merge(input, post_data);
    }

    let webhook_info = json!({
        "incoming": {
            "source_ip": request.ip().to_string(),
            "user_agent": request.header("user-agent"),
            "content_type": request.header("content-type"),
            "received_at": php_json::format(&Timestamp::now()),
        },
    });

    let Some(user) = User::find(trigger.user_id.clone()).await? else {
        return Ok((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "Trigger owner no longer exists." })),
        )
            .into_response());
    };

    let dispatched = runner::dispatch(
        &mut flow,
        &user,
        DispatchOptions {
            input,
            trigger_type: "webhook".to_owned(),
            trigger_id: Some(trigger.id.clone()),
            webhook_info: Some(webhook_info),
            ..DispatchOptions::default()
        },
    )
    .await;
    let run = match dispatched {
        Ok(run) => run,
        Err(error) if error.status() == StatusCode::FORBIDDEN => {
            return Ok((StatusCode::FORBIDDEN, Json(json!({ "error": error.to_string() }))).into_response());
        }
        Err(error) => return Err(error),
    };
    trigger.update().last_triggered_at(Some(Timestamp::now())).await?;

    Ok(Json(json!({
        "status": run.status,
        "run_id": run.id,
        "flow_id": flow.id,
    }))
    .into_response())
}

/// `$request->all()`, or the raw body when the request has no input.
fn resolve_payload(request: &Request, content: &[u8]) -> Map<String, Value> {
    let mut data = php_array(&body_input(request, content));
    for (key, value) in php_array(&query::input(request.uri().query())) {
        data.entry(key).or_insert(value);
    }
    if !data.is_empty() {
        return data;
    }

    if content.is_empty() || content == b"0" {
        return Map::new();
    }
    let raw = String::from_utf8_lossy(content).into_owned();
    match serde_json::from_slice::<Value>(content) {
        Ok(decoded @ (Value::Object(_) | Value::Array(_))) => php_array(&decoded),
        _ => Map::from_iter([("_raw".to_owned(), Value::String(raw))]),
    }
}

/// The body input as Laravel reads it: JSON for JSON requests, otherwise the urlencoded form.
fn body_input(request: &Request, content: &[u8]) -> Value {
    let content_type = request.header("content-type").unwrap_or_default().to_ascii_lowercase();
    if content_type.contains("/json") || content_type.contains("+json") {
        return serde_json::from_slice::<Value>(content).map_or(Value::Null, query::normalize);
    }
    if content_type.starts_with("application/x-www-form-urlencoded") {
        return query::input(std::str::from_utf8(content).ok());
    }

    Value::Null
}

fn assert_payload_complexity(payload: &Map<String, Value>, max_fields: i64, max_depth: i64) -> laravel::Result<()> {
    fn walk<'a>(
        values: impl Iterator<Item = &'a Value>,
        depth: i64,
        items: &mut i64,
        max_fields: i64,
        max_depth: i64,
    ) -> laravel::Result<()> {
        laravel::abort_if(depth > max_depth, 422).map_err(|_| too_deep())?;
        for value in values {
            *items += 1;
            if *items > max_fields {
                return Err(laravel::abort_with(422, "Trigger payload contains too many fields."));
            }
            match value {
                Value::Object(map) => walk(map.values(), depth + 1, items, max_fields, max_depth)?,
                Value::Array(list) => walk(list.iter(), depth + 1, items, max_fields, max_depth)?,
                _ => {}
            }
        }

        Ok(())
    }

    let mut items = 0;
    walk(payload.values(), 1, &mut items, max_fields, max_depth)
}

fn too_deep() -> laravel::Error {
    laravel::abort_with(422, "Trigger payload is nested too deeply.")
}

fn limit(value: i64) -> i64 {
    value.max(1)
}

/// A decoded PHP array as a map, lists keyed by their indexes.
fn php_array(value: &Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map.clone(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item.clone()))
            .collect(),
        _ => Map::new(),
    }
}

/// PHP's `array_merge`: string keys of `right` replace those of `left`, integer keys are appended
/// and renumbered.
fn array_merge(left: Map<String, Value>, right: Map<String, Value>) -> Map<String, Value> {
    let mut merged = Map::new();
    let mut next = 0_i64;
    for (key, value) in left.into_iter().chain(right) {
        if is_integer_key(&key) {
            merged.insert(next.to_string(), value);
            next += 1;
        } else {
            merged.insert(key, value);
        }
    }

    merged
}

fn is_integer_key(key: &str) -> bool {
    key == "0" || (!key.starts_with('0') && !key.starts_with("-0") && key.parse::<i64>().is_ok())
}
