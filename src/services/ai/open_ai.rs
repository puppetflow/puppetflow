use laravel::http::client::{self, PendingRequest, Response};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::json::{
    MessageResult, array_or_empty, body, decoded_arguments, entries, error_message, failure, insert_filled, is_array,
    is_schema_rejected, relax_schema, sort_by_label, text, tool_arguments_json, tools, unsupported_detail,
};

const MODELS_URL: &str = "https://api.openai.com/v1/models";
const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";

pub(super) async fn list_models(api_key: &str) -> laravel::Result<Vec<Value>> {
    let response = request(client::get(MODELS_URL), api_key).await?;
    ensure_success(&response)?;

    let body = body(&response);
    let mut models: Vec<Value> = entries(body.get("data"))
        .into_iter()
        .filter_map(|model| text(model, "id").filter(|_| is_array(model)))
        .filter(|id| !is_unsupported_model(id))
        .map(|id| {
            json!({
                "id": id,
                "label": id,
                "capabilities": resolve_capabilities(id),
                "context_window": null,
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
    let mut input: Vec<Value> = messages.iter().flat_map(input_items).collect();

    // OpenAI rejects json_object output unless an input message mentions "json"...
    let response_format = options.get("response_format").filter(|format| is_array(format));
    let wants_json_object = response_format.and_then(|format| text(format, "type")) == Some("json_object");
    if wants_json_object && !input_mentions_json(&input) {
        input.insert(
            0,
            json!({
                "role": "system",
                "content": [{ "type": "input_text", "text": "Respond with a single valid JSON object." }],
            }),
        );
    }

    let mut payload = Map::new();
    payload.insert("model".to_owned(), json!(model));
    payload.insert("input".to_owned(), Value::Array(input));
    insert_filled(&mut payload, "instructions", options.get("system"));
    insert_filled(&mut payload, "temperature", options.get("temperature"));
    insert_filled(&mut payload, "top_p", options.get("top_p"));
    insert_filled(&mut payload, "max_output_tokens", options.get("max_tokens"));
    if let Some(format) = response_format {
        payload.insert("text".to_owned(), json!({ "format": format }));
    }
    if let Some(tools) = tools(options) {
        let tools = tools
            .into_iter()
            .map(|(name, description, parameters)| {
                json!({
                    "type": "function",
                    "name": name,
                    "description": description,
                    "parameters": parameters,
                    "strict": false,
                })
            })
            .collect();
        payload.insert("tools".to_owned(), Value::Array(tools));
    }

    let mut response = send(api_key, &payload).await?;
    let schema = payload
        .get("text")
        .and_then(|text| text.get("format"))
        .and_then(|format| format.get("schema"))
        .filter(|schema| is_array(schema))
        .cloned();
    if response.failed()
        && let Some(schema) = schema
        && is_schema_rejected(&response, &["invalid schema", "text.format", "response_format"])
    {
        if let Some(Value::Object(format)) = payload.get_mut("text").and_then(|text| text.get_mut("format")) {
            format.insert("schema".to_owned(), relax_schema(&schema));
        }
        response = send(api_key, &payload).await?;
    }

    let mut attempt = 0;
    while attempt < 3 && response.failed() {
        let removable = [
            ("temperature", &["temperature"][..]),
            ("top_p", &["top_p"][..]),
            ("text", &["text.format", "response_format", "structured output"][..]),
        ];
        let removed = removable
            .into_iter()
            .find(|(key, markers)| payload.contains_key(*key) && is_unsupported_option_error(&response, markers));
        let Some((key, _)) = removed else {
            break;
        };

        payload.remove(key);
        response = send(api_key, &payload).await?;
        attempt += 1;
    }
    ensure_success(&response)?;

    let raw = body(&response);
    let raw = if raw.is_object() { raw } else { json!({}) };
    let output = entries(raw.get("output"));
    let output_text: String = output
        .iter()
        .filter(|item| is_array(item))
        .flat_map(|item| entries(item.get("content")))
        .filter(|part| is_array(part) && text(part, "type") == Some("output_text"))
        .filter_map(|part| text(part, "text"))
        .collect();
    let tool_calls: Vec<Value> = output
        .iter()
        .filter(|item| is_array(item) && text(item, "type") == Some("function_call"))
        .map(|item| {
            let id = text(item, "call_id")
                .map(str::to_owned)
                .unwrap_or_else(|| match item.get("id") {
                    Some(Value::String(id)) => id.clone(),
                    Some(Value::Number(id)) => id.to_string(),
                    _ => String::new(),
                });
            let arguments = text(item, "arguments");

            json!({
                "id": id,
                "name": text(item, "name").unwrap_or_default(),
                "arguments": decoded_arguments(arguments),
                "argumentsJson": arguments.unwrap_or("{}"),
            })
        })
        .filter(|call| text(call, "id") != Some("") && text(call, "name") != Some(""))
        .collect();

    Ok(MessageResult {
        text: output_text,
        tool_calls,
        content: array_or_empty(raw.get("output")),
        usage: array_or_empty(raw.get("usage")),
        model: raw.get("model").cloned().unwrap_or_else(|| json!(model)),
        finish_reason: raw.get("status").cloned().unwrap_or(Value::Null),
    }
    .into_map(options, raw))
}

fn input_items(message: &Value) -> Vec<Value> {
    let role = match text(message, "role") {
        Some(role @ ("user" | "assistant" | "system")) => role,
        _ => "user",
    };
    let parts: Vec<&Value> = match message.get("content") {
        Some(content) if is_array(content) => entries(Some(content)),
        _ => Vec::new(),
    };

    let content: Vec<Value> = parts
        .iter()
        .filter(|part| is_array(part))
        .filter_map(|part| match text(part, "type") {
            Some("image") => text(part, "data").map(|data| {
                let mime = text(part, "mime_type").unwrap_or("image/jpeg");
                json!({ "type": "input_image", "image_url": format!("data:{mime};base64,{data}") })
            }),
            Some("text") => text(part, "text").map(|text| {
                let kind = if role == "assistant" {
                    "output_text"
                } else {
                    "input_text"
                };
                json!({ "type": kind, "text": text })
            }),
            _ => None,
        })
        .collect();

    let mut items = Vec::new();
    if !content.is_empty() {
        items.push(json!({ "role": role, "content": content }));
    }
    for part in parts.iter().filter(|part| is_array(part)) {
        if text(part, "type") == Some("tool_call")
            && let (Some(id), Some(name)) = (text(part, "id"), text(part, "name"))
        {
            items.push(json!({
                "type": "function_call",
                "call_id": id,
                "name": name,
                "arguments": tool_arguments_json(part),
            }));
        }
        if text(part, "type") == Some("tool_result")
            && let Some(call_id) = text(part, "tool_call_id")
        {
            items.push(json!({
                "type": "function_call_output",
                "call_id": call_id,
                "output": text(part, "text").unwrap_or_default(),
            }));
        }
    }

    items
}

fn input_mentions_json(input: &[Value]) -> bool {
    input.iter().any(|message| {
        entries(message.get("content"))
            .into_iter()
            .any(|part| is_array(part) && text(part, "text").unwrap_or_default().to_lowercase().contains("json"))
    })
}

fn request(request: PendingRequest, api_key: &str) -> PendingRequest {
    request.accept_json().token(api_key).timeout(120.seconds())
}

async fn send(api_key: &str, payload: &Map<String, Value>) -> laravel::Result<Response> {
    Ok(request(client::post(RESPONSES_URL), api_key).json(payload).await?)
}

fn resolve_capabilities(ai_model_id: &str) -> Value {
    let lowered = ai_model_id.to_lowercase();
    let model = lowered.strip_prefix("ft:").unwrap_or(&lowered);

    if starts_with_any(model, &["o1-mini", "o1-preview", "o3-mini", "codex-mini"]) {
        return capabilities(Some(true), Some(false), Some(true), Some(true));
    }
    if model.contains("-search-preview") {
        return capabilities(Some(true), Some(false), Some(true), Some(true));
    }
    if starts_with_any(model, &["gpt-5.2-pro"]) {
        return capabilities(Some(true), Some(true), Some(false), Some(true));
    }
    if starts_with_any(
        model,
        &[
            "gpt-5",
            "gpt-4.1",
            "gpt-4o",
            "chatgpt-4o",
            "gpt-4-turbo",
            "o1",
            "o3",
            "o4-mini",
            "computer-use-preview",
        ],
    ) {
        return capabilities(Some(true), Some(true), Some(true), Some(true));
    }
    if starts_with_any(model, &["gpt-4", "gpt-3.5", "codex"]) {
        return capabilities(Some(true), Some(false), Some(false), Some(true));
    }

    capabilities(None, None, None, None)
}

fn is_unsupported_model(ai_model_id: &str) -> bool {
    let model = ai_model_id.to_lowercase();

    starts_with_any(
        &model,
        &[
            "text-embedding-",
            "embedding-",
            "text-moderation-",
            "omni-moderation-",
            "dall-e-",
            "gpt-image-",
            "sora-",
            "whisper-",
            "tts-",
        ],
    ) || ["-realtime", "-audio", "-transcribe", "-tts"]
        .iter()
        .any(|marker| model.contains(marker))
}

fn is_unsupported_option_error(response: &Response, markers: &[&str]) -> bool {
    let Some(detail) = unsupported_detail(response, &["unsupported", "not supported", "does not support"]) else {
        return false;
    };
    let body = body(response);
    let param = body
        .get("error")
        .and_then(|error| error.get("param"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_lowercase();

    markers
        .iter()
        .any(|marker| param.contains(marker) || detail.contains(marker))
}

fn starts_with_any(value: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| value.starts_with(prefix))
}

fn capabilities(
    text: Option<bool>,
    vision: Option<bool>,
    structured_output: Option<bool>,
    tools: Option<bool>,
) -> Value {
    json!({
        "text": text,
        "vision": vision,
        "structured_output": structured_output,
        "tools": tools,
    })
}

fn ensure_success(response: &Response) -> laravel::Result<()> {
    if !response.failed() {
        return Ok(());
    }

    let body = body(response);

    Err(failure("OpenAI", response, error_message(&body)))
}
