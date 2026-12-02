use laravel::http::client::{self, PendingRequest, Response};
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::json::{
    MessageResult, body, entries, error_message, failure, insert_filled, is_array, is_schema_rejected, numeric,
    php_array, relax_schema, sort_by_label, text, tool_arguments, tools, unsupported_detail,
};

const MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";

pub(super) async fn list_models(api_key: &str) -> laravel::Result<Vec<Value>> {
    let mut models = Vec::new();
    let mut page_token: Option<String> = None;

    loop {
        let mut query = vec![
            ("key".to_owned(), api_key.to_owned()),
            ("pageSize".to_owned(), "1000".to_owned()),
        ];
        if let Some(page_token) = &page_token {
            query.push(("pageToken".to_owned(), page_token.clone()));
        }
        let response = request(client::get(MODELS_URL)).query(query).await?;
        ensure_success(&response)?;

        let body = body(&response);
        for model in entries(body.get("models")) {
            let Some(name) = text(model, "name").filter(|_| is_array(model)) else {
                continue;
            };
            let generates_content = entries(model.get("supportedGenerationMethods"))
                .into_iter()
                .any(|method| method.as_str() == Some("generateContent"));
            if !generates_content {
                continue;
            }
            let id = match name.strip_prefix("models/") {
                Some(id) if !id.is_empty() => id,
                _ => name,
            };
            models.push(json!({
                "id": id,
                "label": text(model, "displayName").unwrap_or(id),
                "capabilities": {
                    "text": true,
                    "vision": supports_image_input(id),
                    "structured_output": null,
                    "tools": supports_tool_calling(id),
                },
                "context_window": numeric(model.get("inputTokenLimit")),
            }));
        }

        page_token = text(&body, "nextPageToken")
            .filter(|token| !token.is_empty())
            .map(str::to_owned);
        if page_token.is_none() {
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
    // Gemini expects the responses of a parallel tool call turn in a single content, so
    // consecutive same-role contents are merged...
    let mut contents: Vec<(String, Vec<Value>)> = Vec::new();
    for message in messages
        .iter()
        .filter(|message| text(message, "role") != Some("system"))
    {
        let parts: Vec<Value> = entries(message.get("content").filter(|content| is_array(content)))
            .into_iter()
            .filter(|part| is_array(part))
            .filter_map(content_part)
            .collect();
        let role = if text(message, "role") == Some("assistant") {
            "model"
        } else {
            "user"
        };

        match contents.last_mut() {
            Some((last_role, last_parts)) if last_role == role => last_parts.extend(parts),
            _ => contents.push((role.to_owned(), parts)),
        }
    }
    let contents: Vec<Value> = contents
        .into_iter()
        .map(|(role, parts)| json!({ "role": role, "parts": parts }))
        .collect();

    let mut generation_config = Map::new();
    insert_filled(&mut generation_config, "temperature", options.get("temperature"));
    insert_filled(&mut generation_config, "topP", options.get("top_p"));
    insert_filled(&mut generation_config, "maxOutputTokens", options.get("max_tokens"));
    if let Some(format) = options.get("response_format").filter(|format| is_array(format)) {
        generation_config.insert("responseMimeType".to_owned(), json!("application/json"));
        if let Some(schema) = format.get("schema").filter(|schema| is_array(schema)) {
            generation_config.insert("responseJsonSchema".to_owned(), schema.clone());
        }
    }

    let mut payload = Map::new();
    payload.insert("contents".to_owned(), Value::Array(contents));
    if !generation_config.is_empty() {
        payload.insert("generationConfig".to_owned(), Value::Object(generation_config));
    }
    if let Some(system) = options
        .get("system")
        .and_then(Value::as_str)
        .filter(|system| !system.is_empty())
    {
        payload.insert("systemInstruction".to_owned(), json!({ "parts": [{ "text": system }] }));
    }
    if let Some(tools) = tools(options) {
        let declarations: Vec<Value> = tools
            .into_iter()
            .map(|(name, description, schema)| {
                json!({ "name": name, "description": description, "parametersJsonSchema": schema })
            })
            .collect();
        payload.insert("tools".to_owned(), json!([{ "functionDeclarations": declarations }]));
    }

    let url = format!(
        "{MODELS_URL}/{}:generateContent?key={}",
        urlencoding::encode(model),
        urlencoding::encode(api_key)
    );
    let mut response = send(&url, &payload).await?;
    let schema = generation_config_of(&payload)
        .and_then(|config| config.get("responseJsonSchema"))
        .filter(|schema| is_array(schema))
        .cloned();
    if response.failed()
        && let Some(schema) = schema
        && is_schema_rejected(&response, &["schema"])
    {
        if let Some(Value::Object(config)) = payload.get_mut("generationConfig") {
            config.insert("responseJsonSchema".to_owned(), relax_schema(&schema));
        }
        response = send(&url, &payload).await?;
    }

    let removable: [(&[&str], &[&str]); 3] = [
        (&["temperature"], &["temperature"]),
        (&["topP"], &["topp", "top_p"]),
        (
            &["responseJsonSchema", "responseMimeType"],
            &[
                "responsejsonschema",
                "response_json_schema",
                "responsemimetype",
                "structured output",
            ],
        ),
    ];
    let mut attempt = 0;
    while attempt < 3 && response.failed() {
        let removed = removable.iter().find(|(keys, markers)| {
            let has_option =
                generation_config_of(&payload).is_some_and(|config| keys.iter().any(|key| config.contains_key(*key)));

            has_option && is_unsupported_option_error(&response, markers)
        });
        let Some((keys, _)) = removed else {
            break;
        };

        if let Some(Value::Object(config)) = payload.get_mut("generationConfig") {
            for key in *keys {
                config.remove(*key);
            }
        }
        response = send(&url, &payload).await?;
        attempt += 1;
    }
    ensure_success(&response)?;

    let raw = body(&response);
    let raw = if raw.is_object() { raw } else { json!({}) };
    let candidate = raw
        .get("candidates")
        .and_then(|candidates| entries(Some(candidates)).into_iter().next())
        .filter(|candidate| is_array(candidate))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let parts: Vec<Value> = entries(candidate.get("content").and_then(|content| content.get("parts")))
        .into_iter()
        .cloned()
        .collect();
    let output_text: String = parts.iter().filter_map(|part| text(part, "text")).collect();
    let tool_calls: Vec<Value> = parts
        .iter()
        .filter(|part| part.get("functionCall").is_some_and(is_array))
        .enumerate()
        .map(|(index, part)| {
            let call = &part["functionCall"];
            let name = text(call, "name").unwrap_or_default();
            let id = text(call, "id")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("gemini-{index}-{}", if name.is_empty() { "tool" } else { name }));
            let arguments = match call.get("args") {
                Some(args) if is_array(args) => php_array(args.clone()),
                _ => json!([]),
            };
            let arguments_json = match call.get("args") {
                Some(args) if !args.is_null() => args.to_string(),
                _ => "{}".to_owned(),
            };

            json!({
                "id": id,
                "name": name,
                "arguments": arguments,
                "argumentsJson": arguments_json,
                "thoughtSignature": text(part, "thoughtSignature"),
            })
        })
        .filter(|call| text(call, "name") != Some(""))
        .collect();
    let usage = match raw.get("usageMetadata") {
        Some(usage) if is_array(usage) => php_array(usage.clone()),
        _ => json!([]),
    };
    let finish_reason = candidate.get("finishReason").cloned().unwrap_or(Value::Null);

    Ok(MessageResult {
        text: output_text,
        tool_calls,
        content: php_array(Value::Array(parts)),
        usage,
        model: json!(model),
        finish_reason,
    }
    .into_map(options, raw))
}

fn content_part(part: &Value) -> Option<Value> {
    match text(part, "type") {
        Some("image") => text(part, "data").map(|data| {
            json!({ "inlineData": {
                "mimeType": text(part, "mime_type").unwrap_or("image/jpeg"),
                "data": data,
            }})
        }),
        Some("text") => text(part, "text").map(|text| json!({ "text": text })),
        Some("tool_call") => text(part, "name").map(|name| {
            let mut call = Map::new();
            call.insert("name".to_owned(), json!(name));
            call.insert("args".to_owned(), tool_arguments(part));
            if let Some(id) = text(part, "id") {
                call.insert("id".to_owned(), json!(id));
            }
            // Gemini 3 models require the thought signature returned with the function call to be
            // echoed back; the documented placeholder skips the validation when there is none...
            let signature = text(part, "thought_signature")
                .filter(|signature| !signature.is_empty())
                .unwrap_or("skip_thought_signature_validator");

            json!({ "functionCall": call, "thoughtSignature": signature })
        }),
        Some("tool_result") => text(part, "name").map(|name| {
            let mut response = Map::new();
            response.insert("name".to_owned(), json!(name));
            if let Some(id) = text(part, "tool_call_id") {
                response.insert("id".to_owned(), json!(id));
            }
            response.insert(
                "response".to_owned(),
                json!({ "result": text(part, "text").unwrap_or_default() }),
            );

            json!({ "functionResponse": response })
        }),
        _ => None,
    }
}

fn generation_config_of(payload: &Map<String, Value>) -> Option<&Map<String, Value>> {
    payload.get("generationConfig").and_then(Value::as_object)
}

fn supports_image_input(ai_model_id: &str) -> Option<bool> {
    let model = ai_model_id.to_lowercase();
    if model == "gemini-pro" || model == "gemini-1.0-pro" {
        return Some(false);
    }

    model.starts_with("gemini-").then_some(true)
}

fn supports_tool_calling(ai_model_id: &str) -> Option<bool> {
    ai_model_id.to_lowercase().starts_with("gemini-").then_some(true)
}

fn request(request: PendingRequest) -> PendingRequest {
    request.accept_json().timeout(120.seconds())
}

async fn send(url: &str, payload: &Map<String, Value>) -> laravel::Result<Response> {
    Ok(request(client::post(url)).json(payload).await?)
}

fn is_unsupported_option_error(response: &Response, markers: &[&str]) -> bool {
    unsupported_detail(
        response,
        &[
            "unsupported",
            "not supported",
            "does not support",
            "unknown name",
            "cannot find field",
        ],
    )
    .is_some_and(|detail| markers.iter().any(|marker| detail.contains(marker)))
}

fn ensure_success(response: &Response) -> laravel::Result<()> {
    if !response.failed() {
        return Ok(());
    }

    let body = body(response);

    Err(failure("Gemini", response, error_message(&body)))
}
