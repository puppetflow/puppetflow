use std::error::Error as StdError;

use axum::body::{Body, Bytes};
use http_body_util::LengthLimitError;
use laravel::http::StatusCode;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::config::puppetflow::Puppetflow;
use crate::http::errors::{self, RunUnauthorized};
use crate::models::{Flow, FlowTrigger, User};
use crate::services::runs::dispatcher::DispatchOptions;
use crate::services::runs::runner;
use crate::support::json as php_json;
use crate::support::{coerce, php_input};

pub async fn handle(Params(token): Params<String>, request: axum::extract::Request) -> laravel::Result<Response> {
    let config = laravel::config();
    let settings = config.section::<Puppetflow>();
    let (parts, body) = request.into_parts();
    let multipart =
        media_type(parts.headers.get("content-type").and_then(|value| value.to_str().ok())) == "multipart/form-data";
    let max_body = if multipart {
        errors::max_request_bytes(&settings.media)
    } else {
        usize::try_from(limit(settings.trigger_max_payload_bytes)).unwrap_or(usize::MAX)
    };
    let body = axum::body::to_bytes(body, max_body)
        .await
        .map_err(|error| read_error(error, multipart))?;
    let request = Request::from_http(axum::http::Request::from_parts(parts, Body::empty()));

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
        .is_some_and(coerce::truthy);
    if merge_post_data {
        let post_data = resolve_payload(&request, body, multipart).await;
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
            "user_agent": request
                .headers()
                .get("user-agent")
                .map(|value| String::from_utf8_lossy(value.as_bytes())),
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
        Err(error) => {
            let Some(unauthorized) = error.downcast_ref::<RunUnauthorized>() else {
                return Err(error);
            };
            return Ok((error.status(), Json(json!({ "error": unauthorized.0 }))).into_response());
        }
    };
    trigger.update().last_triggered_at(Some(Timestamp::now())).await?;

    Ok(Json(json!({
        "status": run.status,
        "run_id": run.id,
        "flow_id": flow.id,
    }))
    .into_response())
}

fn read_error(error: axum::Error, multipart: bool) -> laravel::Error {
    let over_limit = std::iter::successors(Some(&error as &(dyn StdError + 'static)), |&error| error.source())
        .any(<dyn StdError>::is::<LengthLimitError>);
    match (over_limit, multipart) {
        (true, true) => laravel::abort_with(413, "The POST data is too large."),
        (true, false) => laravel::abort_with(413, "Trigger payload is too large."),
        (false, _) => laravel::Error::new(StatusCode::BAD_REQUEST, error),
    }
}

/// `$request->all()`, or the raw body when the request has no input. PHP keeps no raw body for
/// multipart forms.
async fn resolve_payload(request: &Request, body: Bytes, multipart: bool) -> Map<String, Value> {
    let (fields, files) = body_input(request.header("content-type").unwrap_or_default(), &body).await;
    let mut data = php_array(&fields);
    for (key, value) in php_array(&php_input::query(request.uri().query())) {
        data.entry(key).or_insert(value);
    }
    let mut data = Value::Object(data);
    replace_recursive(&mut data, Value::Object(php_array(&files)));
    let data = php_array(&data);
    if !data.is_empty() {
        return data;
    }

    let content: &[u8] = if multipart { &[] } else { &body };
    if content.is_empty() || content == b"0" {
        return Map::new();
    }
    match serde_json::from_slice::<Value>(content) {
        Ok(decoded @ (Value::Object(_) | Value::Array(_))) => php_array(&decoded),
        _ => Map::from_iter([(
            "_raw".to_owned(),
            Value::String(String::from_utf8_lossy(content).into_owned()),
        )]),
    }
}

/// The body's input and uploaded files as Laravel reads them: JSON when the content type says so,
/// otherwise what PHP parses into `$_POST` and `$_FILES`.
async fn body_input(content_type: &str, body: &Bytes) -> (Value, Value) {
    if content_type.contains("/json") || content_type.contains("+json") {
        return (json_input(body), Value::Null);
    }

    match media_type(Some(content_type)).as_str() {
        "application/x-www-form-urlencoded" => (php_input::query(std::str::from_utf8(body).ok()), Value::Null),
        "multipart/form-data" => multipart_input(content_type, body.clone()).await,
        _ => (Value::Null, Value::Null),
    }
}

/// `$request->json()->all()`: a decoded scalar becomes a one-item array, invalid JSON an empty one.
fn json_input(body: &[u8]) -> Value {
    let body: &[u8] = if body.is_empty() || body == b"0" { b"[]" } else { body };
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Null) | Err(_) => Value::Null,
        Ok(value @ (Value::Object(_) | Value::Array(_))) => php_input::normalize(value),
        Ok(scalar) => php_input::normalize(Value::Array(vec![scalar])),
    }
}

/// The text fields and files of a multipart form. An uploaded file encodes as PHP encodes an
/// `UploadedFile` (`{}`), and a file input left empty as `null`.
async fn multipart_input(content_type: &str, body: Bytes) -> (Value, Value) {
    let Ok(boundary) = multer::parse_boundary(content_type) else {
        return (Value::Null, Value::Null);
    };
    let stream = futures_util::stream::once(async move { Ok::<_, std::convert::Infallible>(body) });
    let mut multipart = multer::Multipart::new(stream, boundary);

    let mut fields = Vec::new();
    let mut files = Vec::new();
    while let Ok(Some(field)) = multipart.next_field().await {
        let Some(name) = field.name().map(str::to_owned) else {
            continue;
        };
        match field.file_name() {
            Some("") => files.push((name, Value::Null)),
            Some(_) => files.push((name, Value::Object(Map::new()))),
            None => {
                if let Ok(text) = field.text().await {
                    fields.push((name, Value::String(text)));
                }
            }
        }
    }

    (php_input::normalize(php_input::form(fields)), php_input::form(files))
}

fn media_type(content_type: Option<&str>) -> String {
    content_type
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// PHP's `array_replace_recursive`.
fn replace_recursive(base: &mut Value, replacement: Value) {
    match (base, replacement) {
        (Value::Array(items), Value::Array(replacements)) => {
            for (index, replacement) in replacements.into_iter().enumerate() {
                match items.get_mut(index) {
                    Some(item) => replace_recursive(item, replacement),
                    None => items.push(replacement),
                }
            }
        }
        (base, replacement) if coerce::is_array(base) && coerce::is_array(&replacement) => {
            let mut merged = php_array(base);
            for (key, value) in php_array(&replacement) {
                match merged.get_mut(&key) {
                    Some(slot) => replace_recursive(slot, value),
                    None => {
                        merged.insert(key, value);
                    }
                }
            }
            *base = Value::Object(merged);
        }
        (base, replacement) => *base = replacement,
    }
}

fn assert_payload_complexity(payload: &Map<String, Value>, max_fields: i64, max_depth: i64) -> laravel::Result<()> {
    fn walk<'a>(
        values: impl Iterator<Item = &'a Value>,
        depth: i64,
        items: &mut i64,
        max_fields: i64,
        max_depth: i64,
    ) -> laravel::Result<()> {
        if depth > max_depth {
            return Err(laravel::abort_with(422, "Trigger payload is nested too deeply."));
        }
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
