use std::cmp::Ordering;

use laravel::http::client::Response;
use serde_json::{Map, Value, json};

const RELAXED_KEYWORDS: [&str; 14] = [
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "uniqueItems",
    "minProperties",
    "maxProperties",
    "minContains",
    "maxContains",
];

pub(super) struct MessageResult {
    pub text: String,
    pub tool_calls: Vec<Value>,
    pub content: Value,
    pub usage: Value,
    pub model: Value,
    pub finish_reason: Value,
}

impl MessageResult {
    pub fn into_map(self, options: &Map<String, Value>, raw: Value) -> Map<String, Value> {
        let include_raw = options.get("include_raw").is_some_and(is_truthy);
        let mut result = Map::new();
        result.insert("text".to_owned(), Value::String(self.text));
        result.insert("toolCalls".to_owned(), Value::Array(self.tool_calls));
        result.insert("content".to_owned(), self.content);
        result.insert("usage".to_owned(), self.usage);
        result.insert("model".to_owned(), self.model);
        result.insert("finishReason".to_owned(), self.finish_reason);
        result.insert("raw".to_owned(), if include_raw { php_array(raw) } else { Value::Null });

        result
    }
}

/// Whether a failed response is the provider rejecting the output JSON Schema itself, rather
/// than auth, quota or an unsupported option.
pub(super) fn is_schema_rejected(response: &Response, markers: &[&str]) -> bool {
    if response.status() != 400 {
        return false;
    }

    let body = body(response);
    let detail = error_message(&body)
        .or_else(|| body.get("message").and_then(Value::as_str))
        .unwrap_or_default()
        .to_lowercase();
    if detail.is_empty() {
        return false;
    }

    markers.iter().any(|marker| detail.contains(&marker.to_lowercase()))
}

/// Removes the value constraints that structured output engines refuse, keeping them as hints in
/// the description so the model still sees them.
pub(super) fn relax_schema(schema: &Value) -> Value {
    let Value::Object(source) = schema else {
        return schema.clone();
    };
    let mut schema = source.clone();

    let mut hints = Vec::new();
    for keyword in RELAXED_KEYWORDS {
        let Some(value) = schema.remove(keyword) else {
            continue;
        };
        hints.push(format!("{keyword} {value}"));
    }
    if !hints.is_empty() {
        let description = schema
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        schema.insert(
            "description".to_owned(),
            Value::String(
                format!("{description} Constraints: {}.", hints.join(", "))
                    .trim()
                    .to_owned(),
            ),
        );
    }

    for keyword in ["properties", "patternProperties", "$defs", "definitions"] {
        if let Some(children) = schema.get_mut(keyword) {
            relax_children(children);
        }
    }
    for keyword in ["allOf", "anyOf", "oneOf", "prefixItems"] {
        if let Some(children) = schema.get_mut(keyword) {
            relax_children(children);
        }
    }
    for keyword in [
        "items",
        "additionalProperties",
        "contains",
        "not",
        "if",
        "then",
        "else",
        "propertyNames",
    ] {
        if let Some(child) = schema.get_mut(keyword)
            && is_array(child)
            && !is_empty(child)
        {
            *child = relax_schema(child);
        }
    }

    Value::Object(schema)
}

fn relax_children(children: &mut Value) {
    match children {
        Value::Object(map) => {
            for child in map.values_mut() {
                if is_array(child) {
                    *child = relax_schema(child);
                }
            }
        }
        Value::Array(list) => {
            for child in list {
                if is_array(child) {
                    *child = relax_schema(child);
                }
            }
        }
        _ => {}
    }
}

/// Tool call arguments as sent by the runtime: the raw JSON wins so that `{}` survives the round trip.
pub(super) fn tool_arguments(part: &Value) -> Value {
    if let Some(raw) = part.get("arguments_json").and_then(Value::as_str)
        && let Ok(decoded @ Value::Object(_)) = serde_json::from_str::<Value>(raw)
    {
        return decoded;
    }

    match part.get("arguments") {
        Some(arguments) if is_array(arguments) && !is_empty(arguments) => arguments.clone(),
        _ => json!({}),
    }
}

/// Tool call arguments sent as a JSON string, as OpenAI-compatible APIs expect them.
pub(super) fn tool_arguments_json(part: &Value) -> String {
    if let Some(raw) = part.get("arguments_json").and_then(Value::as_str) {
        return raw.to_owned();
    }

    match part.get("arguments") {
        Some(arguments) if is_array(arguments) && !is_empty(arguments) => arguments.to_string(),
        _ => "{}".to_owned(),
    }
}

/// Tool call arguments decoded from a JSON string, or an empty list when they don't decode.
pub(super) fn decoded_arguments(raw: Option<&str>) -> Value {
    let decoded = raw
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .map(php_array)
        .unwrap_or(Value::Null);

    if is_truthy(&decoded) { decoded } else { json!([]) }
}

/// A decoded value as an associative PHP array would hold it: empty objects become empty lists.
pub(super) fn php_array(value: Value) -> Value {
    match value {
        Value::Object(map) if map.is_empty() => Value::Array(Vec::new()),
        Value::Object(map) => Value::Object(map.into_iter().map(|(key, value)| (key, php_array(value))).collect()),
        Value::Array(list) => Value::Array(list.into_iter().map(php_array).collect()),
        value => value,
    }
}

pub(super) fn body(response: &Response) -> Value {
    response.json::<Value>().unwrap_or(Value::Null)
}

pub(super) fn error_message(body: &Value) -> Option<&str> {
    body.get("error")
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
}

/// The lowercased provider error message, when the provider says an option isn't supported.
pub(super) fn unsupported_detail(response: &Response, words: &[&str]) -> Option<String> {
    if !response.failed() {
        return None;
    }

    let body = body(response);
    let detail = error_message(&body).unwrap_or_default().to_lowercase();

    words.iter().any(|word| detail.contains(word)).then_some(detail)
}

pub(super) fn failure(provider: &str, response: &Response, detail: Option<&str>) -> laravel::Error {
    let suffix = detail
        .filter(|detail| !detail.is_empty())
        .map(|detail| format!(" {detail}"))
        .unwrap_or_default();

    laravel::Error::msg(format!(
        "{provider} request failed with HTTP {}.{suffix}",
        response.status().as_u16()
    ))
}

pub(super) fn is_array(value: &Value) -> bool {
    value.is_object() || value.is_array()
}

pub(super) fn is_empty(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.is_empty(),
        Value::Array(list) => list.is_empty(),
        _ => false,
    }
}

pub(super) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The entries of a PHP-like array: an object's values or a list's items.
pub(super) fn entries(value: Option<&Value>) -> Vec<&Value> {
    match value {
        Some(Value::Array(list)) => list.iter().collect(),
        Some(Value::Object(map)) => map.values().collect(),
        _ => Vec::new(),
    }
}

pub(super) fn array_or_empty(value: Option<&Value>) -> Value {
    match value {
        Some(value) if is_array(value) => php_array(value.clone()),
        _ => json!([]),
    }
}

/// Whether an option was given, ignoring `null` and empty strings.
pub(super) fn filled(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null() && value.as_str() != Some(""))
}

pub(super) fn insert_filled(payload: &mut Map<String, Value>, key: &str, value: Option<&Value>) {
    if let Some(value) = filled(value) {
        payload.insert(key.to_owned(), value.clone());
    }
}

pub(super) fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(list) => !list.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// A numeric value as an integer, as PHP's `is_numeric` and `(int)` read it.
pub(super) fn numeric(value: Option<&Value>) -> Value {
    match value {
        Some(Value::Number(number)) => number
            .as_i64()
            .map(Value::from)
            .or_else(|| number.as_f64().map(|number| Value::from(number as i64)))
            .unwrap_or(Value::Null),
        Some(Value::String(text)) => text
            .trim()
            .parse::<f64>()
            .ok()
            .map_or(Value::Null, |number| Value::from(number as i64)),
        _ => Value::Null,
    }
}

pub(super) fn default_input_schema() -> Value {
    json!({ "type": "object", "properties": {} })
}

/// The tools of the options that are objects, as `(name, description, input schema)`.
pub(super) fn tools(options: &Map<String, Value>) -> Option<Vec<(String, String, Value)>> {
    let tools = options.get("tools")?;
    if !is_array(tools) || is_empty(tools) {
        return None;
    }

    Some(
        entries(Some(tools))
            .into_iter()
            .filter(|tool| is_array(tool))
            .map(|tool| {
                (
                    text(tool, "name").unwrap_or("tool").to_owned(),
                    text(tool, "description").unwrap_or_default().to_owned(),
                    tool.get("inputSchema")
                        .filter(|schema| is_array(schema))
                        .cloned()
                        .unwrap_or_else(default_input_schema),
                )
            })
            .collect(),
    )
}

pub(super) fn sort_by_label(models: &mut [Value]) {
    models.sort_by(|left, right| {
        natural_cmp(
            text(left, "label").unwrap_or_default(),
            text(right, "label").unwrap_or_default(),
        )
    });
}

/// Case-insensitive natural order, as PHP's `SORT_NATURAL | SORT_FLAG_CASE`.
pub fn natural_cmp(left: &str, right: &str) -> Ordering {
    let left = left.to_lowercase();
    let right = right.to_lowercase();
    let (mut left, mut right) = (left.as_bytes(), right.as_bytes());

    loop {
        match (left.first(), right.first()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) if a.is_ascii_digit() && b.is_ascii_digit() => {
                let left_digits = left.iter().take_while(|byte| byte.is_ascii_digit()).count();
                let right_digits = right.iter().take_while(|byte| byte.is_ascii_digit()).count();
                let left_number = trim_zeros(&left[..left_digits]);
                let right_number = trim_zeros(&right[..right_digits]);
                let ordering = left_number
                    .len()
                    .cmp(&right_number.len())
                    .then_with(|| left_number.cmp(right_number));
                if ordering != Ordering::Equal {
                    return ordering;
                }
                left = &left[left_digits..];
                right = &right[right_digits..];
            }
            (Some(a), Some(b)) => {
                if a != b {
                    return a.cmp(b);
                }
                left = &left[1..];
                right = &right[1..];
            }
        }
    }
}

fn trim_zeros(digits: &[u8]) -> &[u8] {
    let start = digits.iter().take_while(|digit| **digit == b'0').count();

    &digits[start.min(digits.len().saturating_sub(1))..]
}
