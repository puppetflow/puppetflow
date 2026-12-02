use laravel::http::{Next, Request, Response, StatusCode, header, middleware};
use serde_json::{Map, Value};

/// PHP expands a `items.*` rule at the end of the rule list, so the errors of list items follow
/// every other field's errors, grouped by rule, whatever the rule's place among the fields.
#[middleware]
pub async fn order_wildcard_errors(request: Request, next: Next) -> laravel::Result<Response> {
    let response = next.run(request).await;
    let is_json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if response.status() != StatusCode::UNPROCESSABLE_ENTITY || !is_json {
        return Ok(response);
    }

    let (mut parts, body) = response.into_http().into_parts();
    let bytes = laravel::axum::body::to_bytes(body, 1024 * 1024)
        .await
        .unwrap_or_default();
    let body = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(mut json)) if needs_reordering(json.get("errors")) => {
            let Some(Value::Object(errors)) = json.remove("errors") else {
                unreachable!("checked above");
            };
            let errors = reordered(errors);
            if let Some(message) = summary(&errors) {
                json.insert("message".to_owned(), Value::String(message));
            }
            json.insert("errors".to_owned(), Value::Object(errors));
            parts.headers.remove(header::CONTENT_LENGTH);
            serde_json::to_vec(&json).unwrap_or_default()
        }
        _ => bytes.to_vec(),
    };

    Ok(Response::from_http(laravel::axum::http::Response::from_parts(
        parts,
        laravel::axum::body::Body::from(body),
    )))
}

fn is_item_key(key: &str) -> bool {
    key.split('.')
        .any(|segment| !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit()))
}

fn pattern(key: &str) -> String {
    key.split('.')
        .map(|segment| {
            if !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit()) {
                "*"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn needs_reordering(errors: Option<&Value>) -> bool {
    let Some(Value::Object(errors)) = errors else {
        return false;
    };
    let keys: Vec<&String> = errors.keys().collect();

    keys != reordered_keys(&keys)
}

fn reordered_keys<'a>(keys: &[&'a String]) -> Vec<&'a String> {
    let mut ordered: Vec<&String> = keys.iter().copied().filter(|key| !is_item_key(key)).collect();
    let mut patterns: Vec<String> = Vec::new();
    for key in keys.iter().filter(|key| is_item_key(key)) {
        let pattern = pattern(key);
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    for current in &patterns {
        ordered.extend(
            keys.iter()
                .copied()
                .filter(|key| is_item_key(key) && &pattern(key) == current),
        );
    }

    ordered
}

fn reordered(mut errors: Map<String, Value>) -> Map<String, Value> {
    let keys: Vec<String> = errors.keys().cloned().collect();
    let order: Vec<String> = reordered_keys(&keys.iter().collect::<Vec<_>>())
        .into_iter()
        .cloned()
        .collect();
    let mut ordered = Map::with_capacity(errors.len());
    for key in order {
        if let Some(messages) = errors.remove(&key) {
            ordered.insert(key, messages);
        }
    }

    ordered
}

fn summary(errors: &Map<String, Value>) -> Option<String> {
    let mut messages = errors
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(Value::as_str);
    let first = messages.next()?;

    Some(match messages.count() {
        0 => first.to_owned(),
        1 => format!("{first} (and 1 more error)"),
        more => format!("{first} (and {more} more errors)"),
    })
}
