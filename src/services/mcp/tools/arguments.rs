use serde_json::{Map, Value};

/// The arguments of a `tools/call` request.
pub type McpArguments = Map<String, Value>;

/// A text argument; numbers become their text and anything else falls back to the default.
pub fn string(arguments: &McpArguments, key: &str, default: &str) -> String {
    match arguments.get(key) {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Number(number)) => number_text(number),
        _ => default.to_owned(),
    }
}

/// An integer argument, truncating numeric text and decimals; anything else falls back to the default.
pub fn integer(arguments: &McpArguments, key: &str, default: i64) -> i64 {
    match arguments.get(key) {
        Some(Value::Number(number)) => number
            .as_i64()
            .unwrap_or_else(|| number.as_f64().map_or(default, |value| value as i64)),
        Some(Value::String(value)) => numeric(value).map_or(default, |value| value as i64),
        _ => default,
    }
}

fn number_text(number: &serde_json::Number) -> String {
    if number.is_f64()
        && let Some(value) = number.as_f64()
        && value.fract() == 0.0
        && value.abs() < 1e15
    {
        return format!("{value:.0}");
    }

    number.to_string()
}

fn numeric(value: &str) -> Option<f64> {
    let parsed = value
        .trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C'])
        .parse::<f64>()
        .ok()?;

    parsed.is_finite().then_some(parsed)
}
