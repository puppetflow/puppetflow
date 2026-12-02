use laravel::http::client::{self, PendingRequest, Response};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::json::{
    MessageResult, array_or_empty, body, decoded_arguments, entries, error_message, failure, insert_filled, is_array,
    is_schema_rejected, numeric, relax_schema, sort_by_label, text, tool_arguments_json, tools,
};

const MODELS_URL: &str = "https://api.mistral.ai/v1/models";
const COMPLETIONS_URL: &str = "https://api.mistral.ai/v1/chat/completions";

pub(super) async fn list_models(api_key: &str) -> laravel::Result<Vec<Value>> {
    let response = request(client::get(MODELS_URL), api_key).await?;
    ensure_success(&response)?;

    let body = body(&response);
    let mut models: Vec<Value> = entries(body.get("data"))
        .into_iter()
        .filter_map(|model| Some((model, text(model, "id").filter(|_| is_array(model))?)))
        .map(|(model, id)| {
            let capabilities = model.get("capabilities").filter(|value| is_array(value));
            let flag = |key: &str| capabilities.and_then(|capabilities| capabilities.get(key)?.as_bool());

            json!({
                "id": id,
                "label": id,
                "capabilities": {
                    "text": flag("completion_chat"),
                    "vision": flag("vision"),
                    "structured_output": null,
                    "tools": flag("function_calling"),
                },
                "context_window": numeric(model.get("max_context_length")),
            })
        })
        .collect();
    sort_by_label(&mut models);

    Ok(models)
}

pub(super) async fn message(
    api_key: &str,
    model: &str,
    messages: &[Value],
    options: &Map<String, Value>,
) -> laravel::Result<Map<String, Value>> {
    let mut normalized: Vec<Value> = messages.iter().map(normalize_message).collect();
    if let Some(system) = options
        .get("system")
        .and_then(Value::as_str)
        .filter(|system| !system.is_empty())
    {
        normalized.insert(
            0,
            json!({ "role": "system", "content": [{ "type": "text", "text": system }] }),
        );
    }

    let mut payload = Map::new();
    payload.insert("model".to_owned(), json!(model));
    payload.insert("messages".to_owned(), Value::Array(normalized));
    insert_filled(&mut payload, "temperature", options.get("temperature"));
    insert_filled(&mut payload, "top_p", options.get("top_p"));
    insert_filled(&mut payload, "max_tokens", options.get("max_tokens"));
    let response_format = options.get("response_format").filter(|format| is_array(format));
    let format_type = response_format.and_then(|format| text(format, "type"));
    let schema = response_format
        .and_then(|format| format.get("schema"))
        .filter(|schema| format_type == Some("json_schema") && is_array(schema))
        .cloned();
    let schema_name = response_format
        .and_then(|format| text(format, "name"))
        .unwrap_or("response")
        .to_owned();
    if let Some(schema) = &schema {
        payload.insert("response_format".to_owned(), json_schema_format(schema, &schema_name));
    } else if format_type == Some("json_object") {
        payload.insert("response_format".to_owned(), json!({ "type": "json_object" }));
    }
    if let Some(tools) = tools(options) {
        let tools = tools
            .into_iter()
            .map(|(name, description, parameters)| {
                json!({
                    "type": "function",
                    "function": { "name": name, "description": description, "parameters": parameters },
                })
            })
            .collect();
        payload.insert("tools".to_owned(), Value::Array(tools));
    }

    let mut response = send(api_key, &payload).await?;
    if response.failed()
        && let Some(schema) = &schema
        && is_schema_rejected(&response, &["schema", "response_format"])
    {
        payload.insert(
            "response_format".to_owned(),
            json_schema_format(&relax_schema(schema), &schema_name),
        );
        response = send(api_key, &payload).await?;
    }
    ensure_success(&response)?;

    let raw = body(&response);
    let raw = if raw.is_object() { raw } else { json!({}) };
    let choice = raw
        .get("choices")
        .and_then(|choices| entries(Some(choices)).into_iter().next())
        .filter(|choice| is_array(choice))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let message = choice
        .get("message")
        .filter(|message| is_array(message))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let content = message.get("content").cloned().unwrap_or_else(|| json!(""));
    let output_text = content.as_str().unwrap_or_default().to_owned();
    let tool_calls: Vec<Value> = entries(message.get("tool_calls"))
        .into_iter()
        .filter(|call| is_array(call) && call.get("function").is_some_and(is_array))
        .map(|call| {
            let function = &call["function"];
            let arguments = function.get("arguments").and_then(Value::as_str);

            json!({
                "id": super::json::text(call, "id").unwrap_or_default(),
                "name": super::json::text(function, "name").unwrap_or_default(),
                "arguments": decoded_arguments(arguments),
                "argumentsJson": arguments.unwrap_or("{}"),
            })
        })
        .filter(|call| super::json::text(call, "id") != Some("") && super::json::text(call, "name") != Some(""))
        .collect();
    let content = if is_array(&content) {
        array_or_empty(Some(&content))
    } else {
        json!([{ "type": "text", "text": output_text }])
    };

    Ok(MessageResult {
        text: output_text,
        tool_calls,
        content,
        usage: array_or_empty(raw.get("usage")),
        model: raw.get("model").cloned().unwrap_or_else(|| json!(model)),
        finish_reason: choice.get("finish_reason").cloned().unwrap_or(Value::Null),
    }
    .into_map(options, raw))
}

fn normalize_message(message: &Value) -> Value {
    let parts = entries(message.get("content").filter(|content| is_array(content)));

    let tool_result = parts
        .iter()
        .find(|part| is_array(part) && text(part, "type") == Some("tool_result"));
    if let Some(tool_result) = tool_result
        && let Some(tool_call_id) = text(tool_result, "tool_call_id")
    {
        return json!({
            "role": "tool",
            "tool_call_id": tool_call_id,
            "content": text(tool_result, "text").unwrap_or_default(),
        });
    }

    let content: Vec<Value> = parts
        .iter()
        .filter(|part| is_array(part))
        .filter_map(|part| match text(part, "type") {
            Some("image") => text(part, "data").map(|data| {
                let mime = text(part, "mime_type").unwrap_or("image/jpeg");
                json!({ "type": "image_url", "image_url": format!("data:{mime};base64,{data}") })
            }),
            Some("text") => text(part, "text").map(|text| json!({ "type": "text", "text": text })),
            _ => None,
        })
        .collect();
    let tool_calls: Vec<Value> = parts
        .iter()
        .filter(|part| is_array(part) && text(part, "type") == Some("tool_call"))
        .filter_map(|part| {
            let (id, name) = (text(part, "id")?, text(part, "name")?);

            Some(json!({
                "id": id,
                "type": "function",
                "function": { "name": name, "arguments": tool_arguments_json(part) },
            }))
        })
        .collect();

    let role = match text(message, "role") {
        Some(role @ ("user" | "assistant" | "system")) => role,
        _ => "user",
    };
    let mut normalized = json!({ "role": role, "content": content });
    if !tool_calls.is_empty() {
        normalized["tool_calls"] = Value::Array(tool_calls);
    }

    normalized
}

fn json_schema_format(schema: &Value, name: &str) -> Value {
    json!({
        "type": "json_schema",
        "json_schema": { "schema": schema, "name": name, "strict": true },
    })
}

fn request(request: PendingRequest, api_key: &str) -> PendingRequest {
    request.accept_json().token(api_key).timeout(120.seconds())
}

async fn send(api_key: &str, payload: &Map<String, Value>) -> laravel::Result<Response> {
    Ok(request(client::post(COMPLETIONS_URL), api_key).json(payload).await?)
}

fn ensure_success(response: &Response) -> laravel::Result<()> {
    if !response.failed() {
        return Ok(());
    }

    // Mistral returns {"object":"error","message":...}; some proxies wrap it in "error"...
    let body = body(response);
    let detail = error_message(&body).or_else(|| body.get("message").and_then(Value::as_str));

    Err(failure("Mistral", response, detail))
}
