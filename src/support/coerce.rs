//! Loose readers for decoded JSON values that follow the coercion rules the stored data was written with.

use serde_json::Value;

const TRIMMED: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\x0B'];

/// Trims only ASCII spaces, tabs, line breaks, NUL and vertical tabs.
pub fn trim(value: &str) -> &str {
    value.trim_matches(TRIMMED.as_slice())
}

/// An object or a list.
pub fn is_array(value: &Value) -> bool {
    matches!(value, Value::Array(_) | Value::Object(_))
}

/// A list, or an object whose keys are `0..n` in order.
pub fn is_list(value: &Value) -> bool {
    match value {
        Value::Array(_) => true,
        Value::Object(map) => map.keys().enumerate().all(|(index, key)| *key == index.to_string()),
        _ => false,
    }
}

/// An empty list or object.
pub fn is_empty_array(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.is_empty(),
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

pub fn array_len(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(map) => map.len(),
        _ => 0,
    }
}

/// The entries of a list or object, in order.
pub fn array_values(value: &Value) -> Option<Vec<&Value>> {
    match value {
        Value::Array(items) => Some(items.iter().collect()),
        Value::Object(map) => Some(map.values().collect()),
        _ => None,
    }
}

/// The keys and entries of a list or object, with list indexes as keys.
pub fn array_entries(value: &Value) -> Vec<(String, &Value)> {
    match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), item))
            .collect(),
        Value::Object(map) => map.iter().map(|(key, item)| (key.clone(), item)).collect(),
        _ => Vec::new(),
    }
}

/// Reads `key` from a list or object, including `null` entries.
pub fn array_get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => map.get(key),
        Value::Array(items) => key.parse::<usize>().ok().and_then(|index| items.get(index)),
        _ => None,
    }
}

/// Reads `key` from a list or object, treating `null` as missing.
pub fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    array_get(value, key).filter(|item| !item.is_null())
}

pub fn get_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    array_get(value, key).and_then(Value::as_str)
}

/// An integer, but not a float or numeric string.
pub fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) if !number.is_f64() => {
            number.as_i64().or_else(|| number.as_u64().map(|value| value as i64))
        }
        _ => None,
    }
}

pub fn get_int(value: &Value, key: &str) -> Option<i64> {
    array_get(value, key).and_then(as_int)
}

/// A number or a numeric string.
pub fn is_numeric(value: &Value) -> bool {
    match value {
        Value::Number(_) => true,
        Value::String(text) => is_numeric_str(text),
        _ => false,
    }
}

/// An integer as is, or a number or numeric string truncated to an integer.
pub fn to_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => as_int(value).or_else(|| number.as_f64().map(|float| float as i64)),
        Value::String(text) if is_numeric_str(text) => Some(numeric_str_to_int(text)),
        _ => None,
    }
}

/// A scalar converted to text; `true` becomes `"1"` and `false` becomes `""`.
pub fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(true) => Some("1".to_owned()),
        Value::Bool(false) => Some(String::new()),
        Value::Number(number) => Some(number_string(number)),
        _ => None,
    }
}

/// Whether the value reads as "on": `true`, `1`, or text such as `"yes"`, `"on"` or `"true"`.
pub fn to_bool(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::Number(number) => number_string(number) == "1",
        Value::String(text) => matches!(text.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"),
        _ => false,
    }
}

/// Whether the value counts as true in a condition: not `null`, `false`, `0`, `""`, `"0"` or empty.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|float| float != 0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn number_string(number: &serde_json::Number) -> String {
    if !number.is_f64() {
        return number.to_string();
    }

    let float = number.as_f64().unwrap_or_default();
    if float.fract() == 0.0 && float.abs() < 1e15 {
        format!("{float:.0}")
    } else {
        float.to_string()
    }
}

fn is_numeric_str(text: &str) -> bool {
    let text = text
        .trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C'])
        .trim_end_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(position) => (&body[..position], Some(&body[position + 1..])),
        None => (body, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());

    if whole.is_empty() && fraction.is_empty() {
        return false;
    }
    if !digits(whole) || !digits(fraction) {
        return false;
    }

    match exponent {
        None => true,
        Some(exponent) => {
            let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);

            !exponent.is_empty() && digits(exponent)
        }
    }
}

fn numeric_str_to_int(text: &str) -> i64 {
    let text = text.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);

    text.parse::<i64>()
        .unwrap_or_else(|_| text.parse::<f64>().map_or(0, |float| float as i64))
}
