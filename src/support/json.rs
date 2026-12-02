use laravel::time::Timestamp;
use serde::Serializer;
use serde_json::{Map, Value};

const FORMAT: &str = "%Y-%m-%dT%H:%M:%S%.6fZ";

/// Serializes like the frontend has always received dates: `2026-10-05T19:30:00.000000Z`.
pub fn php_datetime<S: Serializer>(value: &Timestamp, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&format(value))
}

pub fn php_datetime_option<S: Serializer>(value: &Option<Timestamp>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => php_datetime(value, serializer),
        None => serializer.serialize_none(),
    }
}

pub fn format(value: &Timestamp) -> String {
    value.strftime(FORMAT).to_string()
}

/// Inserts `key` right after `after`, where the column sits in the table, or last without `after`.
pub fn insert_after(map: &mut Map<String, Value>, after: &str, key: &str, value: Value) {
    let index = map
        .keys()
        .position(|existing| existing == after)
        .map_or(map.len(), |index| index + 1);
    map.shift_insert(index, key.to_owned(), value);
}

/// Moves `keys` to the front of the object, in that order.
pub fn with_leading_keys(value: Value, keys: &[&str]) -> Value {
    let Value::Object(mut object) = value else {
        return value;
    };
    let mut ordered = serde_json::Map::with_capacity(object.len());
    for key in keys {
        if let Some(item) = object.shift_remove(*key) {
            ordered.insert((*key).to_owned(), item);
        }
    }
    ordered.extend(object);

    Value::Object(ordered)
}

/// A float the way `json_encode` writes it, which drops a zero fraction below 1e15.
pub fn php_float(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return Value::from(value as i64);
    }

    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}
