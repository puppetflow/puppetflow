use laravel::http::client::{self, PendingRequest, Response};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::json::{
    MessageResult, array_or_empty, body, entries, error_message, failure, insert_filled, is_array, is_empty,
    is_schema_rejected, numeric, php_array, relax_schema, sort_by_label, text, tool_arguments, tools,
    unsupported_detail,
};

const MODELS_URL: &str = "https://api.anthropic.com/v1/models";
const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";

pub(super) async fn list_models(api_key: &str) -> laravel::Result<Vec<Value>> {
    let mut models = Vec::new();
    let mut after_id: Option<String> = None;

    loop {
        let mut query = vec![("limit".to_owned(), "1000".to_owned())];
        if let Some(after_id) = &after_id {
            query.push(("after_id".to_owned(), after_id.clone()));
        }
        let response = request(client::get(MODELS_URL), api_key).query(query).await?;
        ensure_success(&response)?;

        let body = body(&response);
        for model in entries(body.get("data")) {
            let Some(id) = text(model, "id").filter(|_| is_array(model)) else {
                continue;
            };
            let capabilities = model.get("capabilities").filter(|value| is_array(value));
            let capability = |key: &str| capabilities.and_then(|capabilities| supported(capabilities.get(key)));
            models.push(json!({
                "id": id,
                "label": text(model, "display_name").unwrap_or(id),
                "capabilities": {
                    "text": true,
                    "vision": capability("image_input").unwrap_or(true),
                    "structured_output": capability("structured_outputs"),
                    "tools": true,
                },
                "context_window": numeric(model.get("max_input_tokens")),
            }));
        }

        after_id = if body.get("has_more").is_some_and(super::json::is_truthy) {
            text(&body, "last_id").filter(|id| !id.is_empty()).map(str::to_owned)
        } else {
            None
        };
        if after_id.is_none() {
            break;
        }
    }
    sort_by_label(&mut models);

    Ok(models)
}

pub(super) async fn message(
    api_key: &str,
    model: &str,
    messages: &[Value],
    options: &Map<String, Value>,
) -> laravel::Result<Map<String, Value>> {
    let normalized: Vec<Value> = messages
        .iter()
        .filter(|message| text(message, "role") != Some("system"))
        .map(|message| {
            let content: Vec<Value> = entries(message.get("content").filter(|content| is_array(content)))
                .into_iter()
                .filter(|part| is_array(part))
                .filter_map(content_part)
                .collect();
            let role = if text(message, "role") == Some("assistant") {
                "assistant"
            } else {
                "user"
            };

            json!({ "role": role, "content": content })
        })
        .collect();

    let response_format = options.get("response_format").filter(|format| is_array(format));
    let format_type = response_format.and_then(|format| text(format, "type"));
    let mut system = options.get("system").cloned();
    if format_type == Some("json_object") {
        let instruction = "Return only a valid JSON object.";
        system = Some(match system.as_ref().and_then(Value::as_str) {
            Some(system) if !system.is_empty() => json!(format!("{system}\n\n{instruction}")),
            _ => json!(instruction),
        });
    }

    let mut payload = Map::new();
    payload.insert("model".to_owned(), json!(model));
    payload.insert("messages".to_owned(), Value::Array(normalized));
    insert_filled(&mut payload, "system", system.as_ref());
    let max_tokens = options
        .get("max_tokens")
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or(json!(1024));
    insert_filled(&mut payload, "max_tokens", Some(&max_tokens));
    insert_filled(&mut payload, "temperature", options.get("temperature"));
    insert_filled(&mut payload, "top_p", options.get("top_p"));
    let schema = response_format
        .and_then(|format| format.get("schema"))
        .filter(|schema| format_type == Some("json_schema") && is_array(schema))
        .cloned();
    if let Some(schema) = &schema {
        payload.insert(
            "output_config".to_owned(),
            json!({ "format": { "type": "json_schema", "schema": schema } }),
        );
    }
    if let Some(tools) = tools(options) {
        let tools = tools
            .into_iter()
            .map(|(name, description, input_schema)| {
                json!({ "name": name, "description": description, "input_schema": input_schema })
            })
            .collect();
        payload.insert("tools".to_owned(), Value::Array(tools));
    }

    let mut response = send(api_key, &payload).await?;
    if response.failed()
        && let Some(schema) = &schema
        && is_schema_rejected(&response, &["output_config.format.schema"])
    {
        // Anthropic compiles the schema into a grammar and rejects value constraints...
        payload.insert(
            "output_config".to_owned(),
            json!({ "format": { "type": "json_schema", "schema": relax_schema(schema) } }),
        );
        response = send(api_key, &payload).await?;
    }

    let mut attempt = 0;
    while attempt < 2 && response.failed() {
        let removed = ["temperature", "top_p"]
            .into_iter()
            .find(|option| payload.contains_key(*option) && is_unsupported_option_error(&response, option));
        let Some(option) = removed else {
            break;
        };

        payload.remove(option);
        response = send(api_key, &payload).await?;
        attempt += 1;
    }
    ensure_success(&response)?;

    let raw = body(&response);
    let raw = if raw.is_object() { raw } else { json!({}) };
    let content = entries(raw.get("content"));
    let output_text: String = content
        .iter()
        .filter(|part| is_array(part) && text(part, "type") == Some("text"))
        .filter_map(|part| text(part, "text"))
        .collect();
    let tool_calls: Vec<Value> = content
        .iter()
        .filter(|part| is_array(part) && text(part, "type") == Some("tool_use"))
        .map(|part| {
            let input = part.get("input");
            let arguments = match input {
                Some(input) if is_array(input) => php_array(input.clone()),
                _ => json!([]),
            };
            let arguments_json = match (text(part, "id"), input) {
                (Some(_), Some(input)) if !input.is_null() => input.to_string(),
                (Some(_), _) => "{}".to_owned(),
                (None, _) => "{}".to_owned(),
            };

            json!({
                "id": text(part, "id").unwrap_or_default(),
                "name": text(part, "name").unwrap_or_default(),
                "arguments": arguments,
                "argumentsJson": arguments_json,
            })
        })
        .filter(|call| text(call, "id") != Some("") && text(call, "name") != Some(""))
        .collect();

    Ok(MessageResult {
        text: output_text,
        tool_calls,
        content: array_or_empty(raw.get("content")),
        usage: array_or_empty(raw.get("usage")),
        model: raw.get("model").cloned().unwrap_or_else(|| json!(model)),
        finish_reason: raw.get("stop_reason").cloned().unwrap_or(Value::Null),
    }
    .into_map(options, raw))
}

fn content_part(part: &Value) -> Option<Value> {
    match text(part, "type") {
        Some("image") => text(part, "data").map(|data| {
            json!({
                "type": "image",
                "source": {
                    "type": "base64",
                    "media_type": text(part, "mime_type").unwrap_or("image/jpeg"),
                    "data": data,
                },
            })
        }),
        Some("text") => text(part, "text").map(|text| json!({ "type": "text", "text": text })),
        Some("tool_call") => match (text(part, "id"), text(part, "name")) {
            (Some(id), Some(name)) => Some(json!({
                "type": "tool_use",
                "id": id,
                "name": name,
                "input": tool_arguments(part),
            })),
            _ => None,
        },
        Some("tool_result") => text(part, "tool_call_id").map(|tool_use_id| {
            json!({
                "type": "tool_result",
                "tool_use_id": tool_use_id,
                "content": text(part, "text").unwrap_or_default(),
            })
        }),
        _ => None,
    }
}

fn request(request: PendingRequest, api_key: &str) -> PendingRequest {
    request
        .accept_json()
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .timeout(120.seconds())
}

async fn send(api_key: &str, payload: &Map<String, Value>) -> laravel::Result<Response> {
    Ok(request(client::post(MESSAGES_URL), api_key).json(payload).await?)
}

fn supported(capability: Option<&Value>) -> Option<bool> {
    match capability {
        Some(Value::Bool(supported)) => Some(*supported),
        Some(capability) if is_array(capability) && !is_empty(capability) => {
            capability.get("supported").and_then(Value::as_bool)
        }
        _ => None,
    }
}

fn is_unsupported_option_error(response: &Response, option: &str) -> bool {
    unsupported_detail(
        response,
        &["deprecated", "unsupported", "not supported", "does not support"],
    )
    .is_some_and(|detail| detail.contains(option))
}

fn ensure_success(response: &Response) -> laravel::Result<()> {
    if !response.failed() {
        return Ok(());
    }

    let body = body(response);

    Err(failure("Anthropic", response, error_message(&body)))
}
